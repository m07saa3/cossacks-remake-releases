//! `sim.upgrades`: заказ, цена, прогресс, эффект, связи уровней.
//!
//! Планка сверки — **data**: каждое число со ссылкой `файл:строка` на
//! Steam-копию (пути от `data\scripts\lib\`), допуск ноль. Спека —
//! `docs/spec/upgrades.md`, разбор — `docs/design/m4-upgrades.md`.

use sim::access::{Access, Requirement};
use sim::building::{BuildingClass, Footprint};
use sim::class::{UnitClass, NUM_KINDS, NUM_RESOURCES};
use sim::economy::{RES_FOOD, RES_GOLD, RES_STONE, RES_WOOD};
use sim::fx::Fx;
use sim::start::Century18;
use sim::upgrade::{self, upg_type, UpgradeDef};
use sim::{Command, Map, World};

fn building(sid: &str) -> BuildingClass {
    BuildingClass::simple(sid, 1000, Footprint::rect(2, 2))
}

fn mine_class() -> BuildingClass {
    let mut c = building("eurgol");
    c.usage = sim::building::USAGE_MINE;
    c.peasant_absorber = 5;
    c.produce[RES_GOLD as usize] = 13;
    c
}

fn def(sid: &str, place: &str, itype: u8, value: i64, price: [i64; NUM_RESOURCES]) -> UpgradeDef {
    UpgradeDef {
        cid: 0,
        sid: sid.into(),
        place: place.into(),
        level: 1,
        itype,
        value,
        enabled: true,
        time_frames: 500,
        x: 0,
        y: 0,
        price,
        individual: false,
        requirements: Vec::new(),
        links: Vec::new(),
    }
}

fn world(defs: Vec<UpgradeDef>, buildings: Vec<BuildingClass>) -> World {
    let mut w = World::new(
        1,
        Map::open(64, 64),
        vec![UnitClass {
            sid: "peaaus".into(),
            maxhp: 100,
            speed: Fx::ONE,
            radius: Fx::ONE / 4,
            protection: [0; NUM_KINDS],
            price: [0; NUM_RESOURCES],
            weapon: None,
            build_ticks: 0,
            cost_percent: sim::production::COST_PERCENT_BASE,
            fishing: Default::default(),
            mercenary: false,
            usage: 23,
            aiforce: 0,
            unit_lock: 0,
            artind: -1,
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
        }],
    )
    .with_building_classes(buildings)
    .with_upgrades(defs);
    w.set_resources(0, [1_000_000; NUM_RESOURCES]);
    w
}

/// Индекс апгрейда нации 0 (aus) по sid.
fn ix(w: &World, sid: &str) -> u16 {
    upgrade::def_index(&w.upgrade_defs, 0, sid).unwrap_or_else(|| panic!("нет апгрейда {sid}"))
}

// ---- Статистика улучшений (player.script:1699-1703) --------------------

#[test]
fn completion_tick_survives_rejoin_save_and_replay() {
    use sim::snapshot::{load, save, state_hash};
    let mut r = sim::scenario::sandbox_with(vec![], vec![building("ausaca")], 10, 1);
    let mut d = def(
        "ausaca.1",
        "ausaca",
        upg_type::GEOLOGY,
        0,
        [0; NUM_RESOURCES],
    );
    d.time_frames = 8; // Пять тиков прогресса, включая тик заказа.
    r.upgrades.push(d);
    r.commands = vec![
        (
            0,
            Command::PlaceBuilding {
                owner: 0,
                class: 0,
                pos: Map::tile_center(10, 10),
            },
        ),
        (
            3,
            Command::Upgrade {
                buildings: vec![sim::BuildingId {
                    index: 0,
                    generation: 0,
                }],
                upgrade: 0,
            },
        ),
    ];
    let mut joined = None;
    let w = r.run_with(|tick, w| {
        assert_eq!(w.upgrade_done_tick(0, 0), (tick >= 7).then_some(7));
        if tick == 7 {
            joined = Some(load(&save(w).unwrap()).unwrap());
        }
    });
    let mut joined = joined.unwrap();
    while joined.tick < w.tick {
        joined.step(&[]);
    }
    let loaded = sim::saveload::load(&sim::saveload::save(&w).unwrap()).unwrap();
    let replay = sim::Replay::decode(&r.encode().unwrap())
        .unwrap()
        .run_with(|_, _| {});
    for other in [joined, loaded, replay] {
        assert_eq!(other.upgrade_done_tick(0, 0), Some(7));
        assert_eq!(other.upgrade_done_tick(1, 0), None);
        assert_eq!(state_hash(&other), state_hash(&w));
    }
}

#[test]
fn completion_time_alone_changes_hash_and_clears_with_done() {
    let d = def(
        "ausaca.1",
        "ausaca",
        upg_type::GEOLOGY,
        0,
        [0; NUM_RESOURCES],
    );
    let mut w = world(vec![d], vec![]);
    w.step(&[]);
    assert!(w.set_upgrade_done(0, "ausaca.1"));
    assert_eq!(w.upgrade_done_tick(0, 0), None);
    upgrade::apply(&mut w, None, 0, 0);
    w.step(&[]);
    let mut later = w.clone();
    // Геология уже включена. Повторное применение меняет только timedone.
    upgrade::apply(&mut later, None, 0, 0);
    assert_eq!(w.upgrade_done_tick(0, 0), Some(1));
    assert_eq!(later.upgrade_done_tick(0, 0), Some(2));
    assert_ne!(
        sim::snapshot::state_hash(&w),
        sim::snapshot::state_hash(&later)
    );
    assert!(w.clear_upgrade(0, "ausaca.1"));
    later.clear_upgrade_state(0);
    assert_eq!(w.upgrade_done_tick(0, 0), None);
    assert_eq!(later.upgrade_done_tick(0, 0), None);
}

#[test]
fn timeline_filters_without_discarding_completion_ticks() {
    // showendgamestatistics.inc:262-274. Одинаковые sid разных наций
    // адресуются разными индексами, в шкалу попадает только выполненный.
    let mut defs = vec![];
    for (sid, cid, level, itype) in [
        ("a", 0, 1, upg_type::BALLOON),
        ("b", 0, 1, upg_type::DAMAGE),
        ("c", 0, 2, upg_type::PROTECTION),
        ("d", 0, 3, upg_type::GEOLOGY),
        ("e", 0, 2, upg_type::DAMAGEPERC),
        ("e", 1, 2, upg_type::DAMAGEPERC),
    ] {
        let mut d = def(sid, "ausaca", itype, 0, [0; NUM_RESOURCES]);
        d.cid = cid;
        d.level = level;
        defs.push(d);
    }
    let mut w = world(defs, vec![]);
    upgrade::apply(&mut w, None, 0, 0);
    assert_eq!(w.upgrade_done_tick(0, 0), Some(0));
    w.step(&[]);
    for i in 1..=4 {
        upgrade::apply(&mut w, None, 0, i);
        assert_eq!(w.upgrade_done_tick(0, i), Some(1));
    }
    assert_eq!(w.upgrade_done_tick(0, 5), None);
    assert!(w.upgrade_timeline(0).eq([(&w.upgrade_defs[4], 1)]));
}

// ---- §11: длительность --------------------------------------------------

/// `time` в кадрах × 20/32 = тики; сравнение целое (`8*ticks >= 5*frames`).
#[test]
fn duration_converts_frames_to_ticks() {
    let mut d = def("x.1", "x", upg_type::GEOLOGY, 0, [0; NUM_RESOURCES]);
    // 500 кадров = 15.625 с = 312.5 тика ⇒ готово на 313-м.
    assert!(!d.is_done_at(312));
    assert!(d.is_done_at(313));
    assert_eq!(d.ticks(), 313);
    // 300 кадров (шахта, country.script:3871) = 187.5 тика.
    d.time_frames = 300;
    assert!(!d.is_done_at(187));
    assert!(d.is_done_at(188));
    // 320 кадров = ровно 200 тиков; 1000 кадров = 625.
    d.time_frames = 320;
    assert!(!d.is_done_at(199));
    assert!(d.is_done_at(200));
    d.time_frames = 1000;
    assert_eq!(d.ticks(), 625);
}

// ---- §12.2: цена списывается при заказе, возвращается при отмене --------

#[test]
fn cost_is_paid_on_order_and_refunded_on_cancel() {
    let price = [750, 0, 0, 250, 0, 0]; // мельница `.1`, country.script:3454
    let defs = vec![def("eurmil.1", "eurmil", upg_type::EFFECTFOOD, 140, price)];
    let mut w = world(defs, vec![building("eurmil")]);
    let b = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let before = w.resources(0);
    w.step(&[Command::Upgrade {
        buildings: vec![b],
        upgrade: 0,
    }]);
    assert_eq!(
        w.resources(0)[RES_FOOD as usize],
        before[RES_FOOD as usize] - 750
    );
    assert_eq!(
        w.resources(0)[RES_GOLD as usize],
        before[RES_GOLD as usize] - 250
    );
    assert!(w.buildings[b.index as usize].upgrade.is_some());
    // Прогресс идёт, но эффект ещё не применён.
    for _ in 0..100 {
        w.step(&[]);
    }
    assert_eq!(w.player(0).efficiency(RES_FOOD), 100);
    // Отмена возвращает всё; прогресс теряется (unit.script:5859-5864).
    w.step(&[Command::CancelUpgrade { buildings: vec![b] }]);
    // Возврат — приход: он в накопителе `setres` (`res.script:43`), а до
    // тратимой казны доезжает на ближайшем `WriteRes`
    // (`writeres.inc:87-91`, `sim::treasury`).
    assert_eq!(w.pending_resources(0), before);
    assert!(w.buildings[b.index as usize].upgrade.is_none());
    assert!(!w.has_upgrade(0, "eurmil.1"));
    assert_eq!(w.upgrade_done_tick(0, 0), None);
}

#[test]
fn order_is_refused_without_resources() {
    let defs = vec![def(
        "eurmil.1",
        "eurmil",
        upg_type::EFFECTFOOD,
        140,
        [750, 0, 0, 250, 0, 0],
    )];
    let mut w = world(defs, vec![building("eurmil")]);
    w.set_resources(0, [700, 0, 0, 250, 0, 0]); // еды на 50 меньше нужного
    let b = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    w.step(&[Command::Upgrade {
        buildings: vec![b],
        upgrade: 0,
    }]);
    assert!(w.buildings[b.index as usize].upgrade.is_none());
    assert_eq!(w.resources(0), [700, 0, 0, 250, 0, 0], "ничего не списано");
}

// ---- §6: эффекты ---------------------------------------------------------

/// `effectfood` — аддитивная прибавка к `resefficiency` (player.script:1813).
/// Мельница `.1` (+140) переводит эффективность со 100 на 240, то есть ноша
/// еды 45 → 45*240/100 = 108 (спека §12.5).
#[test]
fn effect_food_raises_gathering_efficiency() {
    let defs = vec![def(
        "eurmil.1",
        "eurmil",
        upg_type::EFFECTFOOD,
        140,
        [0; NUM_RESOURCES],
    )];
    let mut w = world(defs, vec![building("eurmil")]);
    let b = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    w.step(&[Command::Upgrade {
        buildings: vec![b],
        upgrade: 0,
    }]);
    for _ in 0..313 {
        w.step(&[]);
    }
    assert_eq!(w.player(0).efficiency(RES_FOOD), 240);
    assert!(w.has_upgrade(0, "eurmil.1"));
    assert!(
        w.buildings[b.index as usize].upgrade.is_none(),
        "приказ снят"
    );
    // Порция считается целочисленно: 45*240/100 = 108.
    assert_eq!(
        sim::economy::PORTION[RES_FOOD as usize] * i64::from(w.player(0).efficiency(RES_FOOD))
            / 100,
        108
    );
}

/// Академия `.23`/`.24` (+100/+200) и `.8` (+100) — камень и дерево.
#[test]
fn effect_stone_and_wood_stack_additively() {
    let defs = vec![
        def(
            "ausaca.23",
            "ausaca",
            upg_type::EFFECTSTONEPERC,
            100,
            [0; NUM_RESOURCES],
        ),
        def(
            "ausaca.24",
            "ausaca",
            upg_type::EFFECTSTONEPERC,
            200,
            [0; NUM_RESOURCES],
        ),
        def(
            "ausaca.8",
            "ausaca",
            upg_type::EFFECTWOODPERC,
            100,
            [0; NUM_RESOURCES],
        ),
    ];
    let mut w = world(defs, vec![building("ausaca")]);
    let b = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    for sid in ["ausaca.23", "ausaca.24", "ausaca.8"] {
        let u = ix(&w, sid);
        w.step(&[Command::Upgrade {
            buildings: vec![b],
            upgrade: u,
        }]);
        for _ in 0..313 {
            w.step(&[]);
        }
    }
    // Максимум по спеке §5.4: камень 100+300 = 400, дерево 100+100 = 200.
    assert_eq!(w.player(0).efficiency(RES_STONE), 400);
    assert_eq!(w.player(0).efficiency(RES_WOOD), 200);
    // 40*400/100 = 160 камня за ходку, 28*200/100 = 56 дерева.
    assert_eq!(sim::economy::PORTION[RES_STONE as usize] * 400 / 100, 160);
    assert_eq!(sim::economy::PORTION[RES_WOOD as usize] * 200 / 100, 56);
}

/// `fieldlifeperc`: академия `.4` +200 и кузница `.1` +100 (country.script:
/// 3490, 3714) ⇒ fieldlife 300 ⇒ расход поля 25 за удар (спека §5.3).
#[test]
fn field_life_upgrades_change_field_wear() {
    let defs = vec![
        def(
            "ausaca.4",
            "ausaca",
            upg_type::FIELDLIFEPERC,
            200,
            [0; NUM_RESOURCES],
        ),
        def(
            "ausbla.1",
            "ausbla",
            upg_type::FIELDLIFEPERC,
            100,
            [0; NUM_RESOURCES],
        ),
    ];
    let mut w = world(defs, vec![building("ausaca"), building("ausbla")]);
    let aca = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let bla = w.place_building(0, 1, Map::tile_center(20, 20)).unwrap();
    assert_eq!(w.player(0).field_res_dec(), 100);
    for (b, sid) in [(aca, "ausaca.4"), (bla, "ausbla.1")] {
        let u = ix(&w, sid);
        w.step(&[Command::Upgrade {
            buildings: vec![b],
            upgrade: u,
        }]);
        for _ in 0..313 {
            w.step(&[]);
        }
    }
    assert_eq!(w.player(0).field_life, 300);
    assert_eq!(w.player(0).field_res_dec(), 25);
}

#[test]
fn geology_sets_the_player_flag() {
    let defs = vec![def(
        "ausaca.22",
        "ausaca",
        upg_type::GEOLOGY,
        0,
        [0, 0, 0, 250, 0, 0],
    )];
    let mut w = world(defs, vec![building("ausaca")]);
    let b = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    assert!(!w.player(0).geology);
    w.step(&[Command::Upgrade {
        buildings: vec![b],
        upgrade: 0,
    }]);
    for _ in 0..313 {
        w.step(&[]);
    }
    assert!(w.player(0).geology);
}

// ---- §12.7: индивидуальные апгрейды шахты -------------------------------

#[test]
fn mine_upgrade_is_individual_and_raises_only_its_own_capacity() {
    let mut d1 = def(
        "eurgol.1",
        "eurgol",
        upg_type::SINGLE_INSIDE_MINE,
        5,
        [1000, 0, 0, 1250, 0, 0],
    );
    d1.level = 2;
    d1.individual = true;
    d1.time_frames = 300;
    let mut w = world(vec![d1], vec![mine_class()]);
    let a = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let b = w.place_building(0, 0, Map::tile_center(20, 20)).unwrap();
    w.step(&[Command::Upgrade {
        buildings: vec![a],
        upgrade: 0,
    }]);
    for _ in 0..188 {
        w.step(&[]);
    }
    // +5 мест у ЭТОЙ шахты (player.script:1962), соседняя не тронута.
    assert_eq!(w.buildings[a.index as usize].add_peasant_absorber, 5);
    assert_eq!(w.buildings[a.index as usize].upg_level, 1);
    assert_eq!(sim::mine::capacity(&w, a.index as usize), 10);
    assert_eq!(w.buildings[b.index as usize].add_peasant_absorber, 0);
    assert_eq!(sim::mine::capacity(&w, b.index as usize), 5);
    // `done` у индивидуального НЕ ставится (player.script:1699-1703):
    // апгрейд можно повторить на другой шахте.
    assert!(!w.has_upgrade(0, "eurgol.1"));
    assert_eq!(w.upgrade_done_tick(0, 0), None);
    assert_eq!(upgrade::access(&w, 0, 0), Access::Ok);
}

/// Кнопка индивидуального апгрейда видна, только когда
/// `upgrade.level = obj.individual.upglevel + 2` (unit.script:10269).
#[test]
fn individual_upgrade_requires_matching_object_level() {
    let mut d2 = def(
        "eurgol.2",
        "eurgol",
        upg_type::SINGLE_INSIDE_MINE,
        8,
        [0; NUM_RESOURCES],
    );
    d2.level = 3;
    d2.individual = true;
    let mut w = world(vec![d2], vec![mine_class()]);
    let a = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    // upglevel = 0, уровень апгрейда 3 ≠ 0+2 — заказ не проходит.
    w.step(&[Command::Upgrade {
        buildings: vec![a],
        upgrade: 0,
    }]);
    assert!(w.buildings[a.index as usize].upgrade.is_none());
    // После первого уровня (upglevel = 1) — проходит.
    w.buildings[a.index as usize].upg_level = 1;
    w.step(&[Command::Upgrade {
        buildings: vec![a],
        upgrade: 0,
    }]);
    assert!(w.buildings[a.index as usize].upgrade.is_some());
}

// ---- §12.3: цепочка уровней и связи -------------------------------------

#[test]
fn links_enable_the_next_level_only_after_the_previous_one() {
    let mut d1 = def(
        "eurmil.1",
        "eurmil",
        upg_type::EFFECTFOOD,
        140,
        [0; NUM_RESOURCES],
    );
    let mut d2 = def(
        "eurmil.2",
        "eurmil",
        upg_type::EFFECTFOOD,
        180,
        [0; NUM_RESOURCES],
    );
    d2.enabled = false; // country.script:3466 — второй уровень выключен
    d1.links = vec![1]; // country.script:3453 — связь .1 → .2
    let mut w = world(vec![d1, d2], vec![building("eurmil")]);
    let one = ix(&w, "eurmil.1");
    let two = ix(&w, "eurmil.2");
    let b = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    assert_eq!(upgrade::access(&w, 0, two), Access::NotEnabled);
    w.step(&[Command::Upgrade {
        buildings: vec![b],
        upgrade: two,
    }]);
    assert!(
        w.buildings[b.index as usize].upgrade.is_none(),
        "заказ отбит"
    );

    w.step(&[Command::Upgrade {
        buildings: vec![b],
        upgrade: one,
    }]);
    for _ in 0..313 {
        w.step(&[]);
    }
    assert!(w.has_upgrade(0, "eurmil.1"));
    // Первый уровень выполнен — второй включился (player.script:1996).
    assert_eq!(upgrade::access(&w, 0, two), Access::Ok);
    // А сам первый больше недоступен: `done` (player.script:355).
    assert_eq!(upgrade::access(&w, 0, one), Access::NotEnabled);
    w.step(&[Command::Upgrade {
        buildings: vec![b],
        upgrade: two,
    }]);
    for _ in 0..313 {
        w.step(&[]);
    }
    assert_eq!(w.player(0).efficiency(RES_FOOD), 100 + 140 + 180);
}

/// Связь «на себя» делает апгрейд повторяемым (`aca.21`, `aca.26`, `por.1`,
/// country.script:3472-3473, 3992; player.script:1992-1999).
#[test]
fn self_link_makes_the_upgrade_repeatable() {
    let mut d = def(
        "ausaca.26",
        "ausaca",
        upg_type::EFFECTFOOD,
        1,
        [0; NUM_RESOURCES],
    );
    d.links = vec![0];
    let mut w = world(vec![d], vec![building("ausaca")]);
    let b = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    for _ in 0..3 {
        w.step(&[Command::Upgrade {
            buildings: vec![b],
            upgrade: 0,
        }]);
        for _ in 0..313 {
            w.step(&[]);
        }
    }
    assert!(!w.has_upgrade(0, "ausaca.26"), "done снова сброшен связью");
    assert_eq!(w.upgrade_done_tick(0, 0), None);
    assert_eq!(w.player(0).efficiency(RES_FOOD), 103, "применён трижды");
}

// ---- §9.2, §5: доступность ----------------------------------------------

#[test]
fn requirement_building_must_be_built() {
    let mut d = def(
        "ausaca.8",
        "ausaca",
        upg_type::EFFECTWOODPERC,
        100,
        [0; NUM_RESOURCES],
    );
    // Требование `<csid>bla` (country.script:3517) — индекс класса кузницы 1.
    d.requirements = vec![Requirement::building(1)];
    let mut w = world(vec![d], vec![building("ausaca"), building("ausbla")]);
    let aca = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    assert_eq!(upgrade::access(&w, 0, 0), Access::NoPrerequisite);
    // Фундамент не считается: нужен ДОСТРОЕННЫЙ (player.script:396).
    let bla = w.place_foundation(0, 1, Map::tile_center(20, 20)).unwrap();
    assert_eq!(upgrade::access(&w, 0, 0), Access::NoPrerequisite);
    let maxhp = w.building_classes[1].maxhp;
    w.buildings[bla.index as usize].hp = maxhp;
    w.step(&[]);
    assert_eq!(upgrade::access(&w, 0, 0), Access::Ok);
    w.step(&[Command::Upgrade {
        buildings: vec![aca],
        upgrade: 0,
    }]);
    assert!(w.buildings[aca.index as usize].upgrade.is_some());
}

#[test]
fn same_upgrade_cannot_run_in_two_buildings_at_once() {
    let d = def(
        "ausaca.1",
        "ausaca",
        upg_type::EFFECTFOOD,
        40,
        [0; NUM_RESOURCES],
    );
    let mut w = world(vec![d], vec![building("ausaca")]);
    let a = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let b = w.place_building(0, 0, Map::tile_center(20, 20)).unwrap();
    w.step(&[Command::Upgrade {
        buildings: vec![a],
        upgrade: 0,
    }]);
    w.step(&[Command::Upgrade {
        buildings: vec![b],
        upgrade: 0,
    }]);
    // `inprogress` (unit.script:10298) блокирует второй заказ.
    assert!(w.buildings[a.index as usize].upgrade.is_some());
    assert!(w.buildings[b.index as usize].upgrade.is_none());
}

#[test]
fn upgrade_of_another_nation_is_not_available() {
    let mut d = def(
        "fraaca.1",
        "fraaca",
        upg_type::EFFECTFOOD,
        40,
        [0; NUM_RESOURCES],
    );
    d.cid = 1; // fra
    let mut w = world(vec![d], vec![building("fraaca")]);
    let b = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    // Игрок — нация 0 (aus).
    assert_eq!(upgrade::access(&w, 0, 0), Access::NotEnabled);
    w.step(&[Command::Upgrade {
        buildings: vec![b],
        upgrade: 0,
    }]);
    assert!(w.buildings[b.index as usize].upgrade.is_none());
    // Сменили нацию — тот же апгрейд доступен.
    w.set_nation(0, 1);
    assert_eq!(upgrade::access(&w, 0, 0), Access::Ok);
}

/// Разрушение постройки отменяет апгрейд с возвратом (miscext.script:1129-1130).
#[test]
fn demolishing_the_building_refunds_the_upgrade() {
    let price = [1000, 0, 0, 1250, 0, 0];
    let defs = vec![def("eurmil.1", "eurmil", upg_type::EFFECTFOOD, 140, price)];
    let mut w = world(defs, vec![building("eurmil")]);
    let b = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let before = w.resources(0);
    w.step(&[Command::Upgrade {
        buildings: vec![b],
        upgrade: 0,
    }]);
    assert_ne!(w.resources(0), before);
    w.demolish_building(b);
    // Возврат — приход: он в накопителе `setres` (`res.script:43`), а до
    // тратимой казны доезжает на ближайшем `WriteRes`
    // (`writeres.inc:87-91`, `sim::treasury`).
    assert_eq!(w.pending_resources(0), before);
    // Апгрейд снова можно заказать: `inprogress` снят.
    assert_eq!(upgrade::access(&w, 0, 0), Access::Ok);
}

// ---- продуктовые данные: справочник наций -------------------------------

/// Числа дерева апгрейдов доезжают до ядра через `classgen::build_upgrades`.
#[test]
fn nation_upgrade_table_matches_country_script() {
    let buildings: Vec<BuildingClass> = Vec::new();
    let units: Vec<UnitClass> = Vec::new();
    let defs = sim::classgen::build_upgrades(&buildings, &units);
    let get = |cid: u8, sid: &str| {
        let i = upgrade::def_index(&defs, cid, sid)
            .unwrap_or_else(|| panic!("нет {sid} у нации {cid}"));
        defs[i as usize].clone()
    };

    // Мельница `.1`: effectfood 140, 500 кадров, 750 еды и 250 золота
    // (country.script:3454); у Турции еда 600 (country.script:3456).
    let mil = get(0, "eurmil.1");
    assert_eq!((mil.itype, mil.value), (upg_type::EFFECTFOOD, 140));
    assert_eq!(mil.time_frames, 500);
    assert_eq!(mil.price, [750, 0, 0, 250, 0, 0]);
    assert!(mil.enabled);
    let tur_mil = get(10, "turmil.1");
    assert_eq!(tur_mil.price, [600, 0, 0, 250, 0, 0]);

    // Академия: `.1` 40 (3474), у Франции дерево 190 и золото 315 (3476).
    assert_eq!(get(0, "ausaca.1").price, [0, 200, 0, 325, 0, 0]);
    assert_eq!(get(1, "fraaca.1").price, [0, 190, 0, 315, 0, 0]);
    // `.4` fieldlifeperc 200 (3490), у Алжира дерево 700 (3493).
    let aca4 = get(0, "ausaca.4");
    assert_eq!((aca4.itype, aca4.value), (upg_type::FIELDLIFEPERC, 200));
    assert_eq!(aca4.price, [0, 1000, 0, 475, 0, 0]);
    assert_eq!(get(11, "algaca.4").price, [0, 700, 0, 475, 0, 0]);
    // `.22` геология 250 золота (3613), `.24` +200 камня (3615).
    assert_eq!(get(0, "ausaca.22").price, [0, 0, 0, 250, 0, 0]);
    assert_eq!(get(0, "ausaca.24").price, [4200, 0, 0, 1550, 0, 12520]);
    // Кузница `.1` fieldlifeperc 100 (3714).
    let bla = get(0, "ausbla.1");
    assert_eq!((bla.itype, bla.value), (upg_type::FIELDLIFEPERC, 100));
    assert_eq!(bla.price, [0, 400, 0, 90, 0, 0]);

    // Шахты: лестница 5/8/10/12/15/40 и цены (country.script:3871-3881).
    let ladder = [
        (5, [1000, 0, 0, 1250, 0, 0], true),
        (8, [5250, 0, 0, 4950, 0, 0], false),
        (10, [12500, 0, 0, 9250, 0, 0], false),
        (12, [15800, 0, 0, 18500, 0, 0], false),
        (15, [19800, 0, 0, 21050, 0, 0], false),
        (40, [50200, 0, 0, 25950, 0, 0], false),
    ];
    for member in ["gol", "iro", "coa"] {
        for (n, (value, price, enabled)) in ladder.iter().enumerate() {
            let u = get(0, &format!("eur{member}.{}", n + 1));
            assert_eq!(u.itype, upg_type::SINGLE_INSIDE_MINE);
            assert_eq!(u.value, *value, "eur{member}.{}", n + 1);
            assert_eq!(u.price, *price, "eur{member}.{}", n + 1);
            assert_eq!(u.enabled, *enabled);
            assert!(u.individual, "шахтные апгрейды bindividual");
            assert_eq!(u.level as usize, n + 2, "level = n+1 (country.script:3871)");
            assert_eq!(u.time_frames, 300);
            assert_eq!(u.place, format!("eur{member}"));
        }
    }
    // У нации без XVIII века `.6` дешевле: 7080 еды и 25410 золота (3884).
    assert_eq!(get(21, "eurgol.6").price, [7080, 0, 0, 25410, 0, 0]);
    // XVIII век: у Австрии есть, у Шотландии нет (country.script:3435).
    let cen = get(0, "auscen.1");
    assert_eq!(cen.price, [30000, 0, 0, 5000, 2000, 2000]);
    assert_eq!(cen.itype, upg_type::ENABLEUNIT);
    assert!(upgrade::def_index(&defs, 21, "scocen.1").is_none());
    // Цена XVIII века по нациям (country.script:3440-3447).
    assert_eq!(get(1, "fracen.1").price, [40000, 0, 0, 3500, 4000, 4000]);
    assert_eq!(get(8, "prucen.1").price, [20000, 0, 0, 6500, 1100, 1100]);

    // Связи: `.1 → .2`, `.2 → .3`, у наций с XVIII веком `cen.1 → .4`,
    // у остальных `.3 → .4` (country.script:3858-3865).
    let link_targets = |cid: u8, sid: &str| -> Vec<String> {
        let i = upgrade::def_index(&defs, cid, sid).unwrap();
        defs[i as usize]
            .links
            .iter()
            .map(|t| defs[*t as usize].sid.clone())
            .collect()
    };
    assert_eq!(link_targets(0, "eurgol.1"), ["eurgol.2"]);
    assert!(link_targets(0, "auscen.1").contains(&"eurgol.4".to_string()));
    assert_eq!(link_targets(0, "eurgol.3"), Vec::<String>::new());
    assert_eq!(link_targets(21, "eurgol.3"), ["eurgol.4"]);
}

// ---- Start-century (player.script:2616-2637, 1699-1705, 1985-1999) ----

fn check_century_links(w: &World, owner: u8, cid: u8, open: bool) {
    let access = |sid: &str| {
        let def = upgrade::def_index(&w.upgrade_defs, cid, sid).unwrap();
        upgrade::access(w, owner, def)
    };
    // country.script:3853-3865, 3932-3939.
    for sid in ["eurgol.4", "euriro.4", "eurcoa.4", "ferry.1"] {
        assert_eq!(access(sid).is_ok(), open, "{cid} {sid}");
    }
    for sid in ["eurgol", "euriro", "eurcoa"] {
        for level in [5, 6] {
            assert_eq!(access(&format!("{sid}.{level}")), Access::NotEnabled);
        }
    }
}

#[test]
fn starting_century_applies_every_country_to_every_slot_in_both_modes() {
    use sim::world::MAX_PLAYERS;
    let defs = sim::classgen::build_upgrades(&[], &[]);
    let countries = data::nation::COUNTRY_SIDS;
    for (batch, nations) in countries.chunks(MAX_PLAYERS).enumerate() {
        for sandbox in [false, true] {
            for century18 in [Century18::Default, Century18::No, Century18::With] {
                let granted = century18 == Century18::With;
                let mut w = world(defs.clone(), vec![]);
                for (owner, _) in nations.iter().enumerate() {
                    w.set_nation(owner as u8, (batch * MAX_PLAYERS + owner) as u8);
                }
                let bank = w.resources(0);
                let start = sim::start::MatchStart {
                    slots: vec![0, 1],
                    century18,
                    sandbox,
                    ..Default::default()
                };
                sim::start::deploy(&mut w, 1, &start);
                assert_eq!(w.stage() == sim::MatchStage::Sandbox, sandbox);
                assert_eq!(w.resources(0), bank);
                assert_eq!(w.pending_resources(0), bank);
                assert_eq!(w.stat(0).res_on_upgrade, [0; NUM_RESOURCES]);
                let restored = sim::snapshot::load(&sim::snapshot::save(&w).unwrap()).unwrap();
                assert_eq!(
                    sim::snapshot::state_hash(&restored),
                    sim::snapshot::state_hash(&w)
                );
                for owner in 0..MAX_PLAYERS as u8 {
                    assert!(restored.upgrade_timeline(owner).next().is_none());
                    let home = (batch * MAX_PLAYERS + usize::from(owner)) as u8;
                    for (cid, csid) in countries.iter().enumerate() {
                        let cid = cid as u8;
                        let sid = format!("{csid}cen.1");
                        let def = upgrade::def_index(&defs, cid, &sid);
                        // country.script:3435. У служебной нации mis нет дерева.
                        if matches!(*csid, "ukr" | "tur" | "alg" | "sco" | "mis") {
                            assert!(def.is_none());
                            assert!(!restored.has_upgrade(owner, &sid));
                            continue;
                        }
                        let def = def.unwrap();
                        assert_eq!(
                            restored.upgrade_defs[def as usize].enabled,
                            century18 != Century18::No
                        );
                        assert_eq!(restored.has_upgrade(owner, &sid), granted);
                        assert_eq!(restored.upgrade_done_tick(owner, def), granted.then_some(0));
                        assert_eq!(restored.upgrade_start_tick(owner, def), None);
                        if cid == home {
                            check_century_links(&restored, owner, cid, granted);
                        } else {
                            assert_eq!(upgrade::access(&restored, owner, def), Access::NotEnabled);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn century_ban_blocks_orders_before_payment_but_keeps_existing_research() {
    let buildings = [
        "ausaca", "ausart", "ausba2", "auscen", "austem", "scoba2", "scobla",
    ]
    .map(building)
    .to_vec();
    let defs = sim::classgen::build_upgrades(&buildings, &[]);
    let mut w = world(defs, buildings);
    sim::classgen::attach_production(&mut w.building_classes, &mut w.classes);
    w.set_nation(2, data::nation::cid_by_sid("sco").unwrap());
    let age = ix(&w, "auscen.1");
    // country.script:3438. Две стороны одной страны, у второй век уже изучен.
    upgrade::apply(&mut w, None, 1, age);
    let start = sim::start::MatchStart {
        slots: vec![0, 1, 2],
        century18: Century18::No,
        sandbox: true,
        ..Default::default()
    };
    sim::start::deploy(&mut w, 1, &start);
    assert_eq!(upgrade::access(&w, 0, age), Access::NotEnabled);
    assert_eq!(w.upgrade_done_tick(1, age), Some(0));
    check_century_links(&w, 1, 0, true);
    // country.script:2934–2937. Для шотландской казармы достаточно кузницы.
    assert_eq!(
        sim::access::construct_access(&w, 0, 2),
        Access::NoPrerequisite
    );
    assert_eq!(sim::access::construct_access(&w, 1, 2), Access::Ok);
    assert_eq!(
        sim::access::construct_access(&w, 2, 5),
        Access::NoPrerequisite
    );
    w.place_building(2, 6, Map::tile_center(40, 10)).unwrap();
    assert_eq!(sim::access::construct_access(&w, 2, 5), Access::Ok);
    for class in [0, 1, 4] {
        w.place_building(0, class, Map::tile_center(10 + 5 * i32::from(class), 10))
            .unwrap();
    }
    let center = w.place_building(0, 3, Map::tile_center(35, 10)).unwrap();
    let price = [30000, 0, 0, 5000, 2000, 2000];
    w.set_resources(0, price);
    assert!(upgrade::can_afford(&w, 0, age));
    w.step(&[Command::Upgrade {
        buildings: vec![center],
        upgrade: age,
    }]);
    assert_eq!(w.resources(0), price);
    assert_eq!(w.pending_resources(0), price);
    assert_eq!(w.stat(0).res_on_upgrade, [0; NUM_RESOURCES]);
    assert!(w.building(center).unwrap().upgrade.is_none());
    assert_eq!(w.upgrade_start_tick(0, age), None);
    assert_eq!(w.upgrade_done_tick(0, age), None);
    check_century_links(&w, 0, 0, false);
}

#[test]
fn countries_without_a_century_need_the_third_mine_upgrade() {
    let defs = sim::classgen::build_upgrades(&[], &[]);
    let mut w = world(defs, vec![]);
    let slots = ["ukr", "tur", "alg", "sco"];
    for (owner, csid) in slots.iter().enumerate() {
        w.set_nation(owner as u8, data::nation::cid_by_sid(csid).unwrap());
    }
    let start = sim::start::MatchStart {
        slots: (0..slots.len() as u8).collect(),
        century18: sim::start::Century18::With,
        ..Default::default()
    };
    sim::start::deploy(&mut w, 1, &start);
    for owner in start.slots {
        let cid = data::nation::cid_by_sid(slots[owner as usize]).unwrap();
        for sid in ["eurgol", "euriro", "eurcoa"] {
            let third = upgrade::def_index(&w.upgrade_defs, cid, &format!("{sid}.3")).unwrap();
            let fourth = upgrade::def_index(&w.upgrade_defs, cid, &format!("{sid}.4")).unwrap();
            assert_eq!(upgrade::access(&w, owner, fourth), Access::NotEnabled);
            upgrade::apply(&mut w, None, owner, third);
            assert_eq!(upgrade::access(&w, owner, fourth), Access::Ok);
        }
    }
}

#[test]
fn starting_century_accepts_index_zero_and_uses_the_current_tick() {
    let age = def(
        "auscen.1",
        "auscen",
        upg_type::ENABLEUNIT,
        0,
        [0; NUM_RESOURCES],
    );
    let mut w = world(vec![age], vec![]);
    w.step(&[]);
    let start = sim::start::MatchStart {
        century18: sim::start::Century18::With,
        sandbox: true,
        ..Default::default()
    };
    sim::start::deploy(&mut w, 1, &start);
    assert_eq!(w.upgrade_done_tick(0, 0), Some(1));
    assert_eq!(w.upgrade_done_tick(1, 0), Some(1));
}

#[test]
fn researched_century_opens_the_same_links_only_at_completion() {
    let buildings = ["auscen", "ausaca", "austem", "ausart"]
        .map(building)
        .to_vec();
    let defs = sim::classgen::build_upgrades(&buildings, &[]);
    let mut w = world(defs, buildings);
    let age = ix(&w, "auscen.1");
    let center = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    for class in 1..=3 {
        w.place_building(0, class, Map::tile_center(10 + 5 * i32::from(class), 10))
            .unwrap();
    }
    w.step(&[Command::Upgrade {
        buildings: vec![center],
        upgrade: age,
    }]);
    // country.script:3438, 300 кадров. Первый тик заказа уже дал один тик прогресса.
    for _ in 1..187 {
        w.step(&[]);
    }
    assert_eq!(w.upgrade_done_tick(0, age), None);
    check_century_links(&w, 0, 0, false);
    w.step(&[]);
    assert_eq!(w.upgrade_done_tick(0, age), Some(187));
    check_century_links(&w, 0, 0, true);
    check_century_links(&w, 1, 0, false);
}

#[test]
fn captured_mine_keeps_its_level_and_uses_the_new_owners_starting_century() {
    let mut mine = mine_class();
    mine.bcapture = true;
    let defs = sim::classgen::build_upgrades(&[mine.clone()], &[]);
    let mut w = world(defs, vec![mine]);
    w.set_nation(1, 1); // fra
    w.set_resources(1, [1_000_000; NUM_RESOURCES]);
    w.set_teams(&[0, 0]);
    w.classes[0].usage = 21; // боевой юнит, unit.script:2094-2098
    let id = w.place_building(0, 0, Map::tile_center(20, 20)).unwrap();
    let bi = id.index as usize;
    w.buildings[bi].upg_level = 3;
    let start = sim::start::MatchStart {
        slots: vec![0, 1],
        century18: sim::start::Century18::With,
        sandbox: true,
        ..Default::default()
    };
    sim::start::deploy(&mut w, 1, &start);
    assert_eq!(w.buildings[bi].upg_level, 3);
    assert_eq!(w.buildings[bi].add_peasant_absorber, 0);
    w.spawn(1, 0, Map::tile_center(23, 20));
    w.buildings[bi].capture_timer = 0;
    w.step(&[]);
    assert_eq!(w.buildings[bi].owner, 1);
    assert_eq!(w.buildings[bi].upg_level, 3);
    let austrian = ix(&w, "eurgol.4");
    let french = upgrade::def_index(&w.upgrade_defs, 1, "eurgol.4").unwrap();
    w.step(&[Command::Upgrade {
        buildings: vec![id],
        upgrade: austrian,
    }]);
    assert!(w.buildings[bi].upgrade.is_none());
    w.step(&[Command::Upgrade {
        buildings: vec![id],
        upgrade: french,
    }]);
    assert_eq!(w.buildings[bi].upgrade.unwrap().def, french);
    assert_eq!(w.stat(1).res_on_mines, [15800, 0, 0, 18500, 0, 0]); // country.script:3877
}

// ---- «доезжает до продукта»: все записи реестра ------------------------

/// Реестр `inventory/inventory.ron` знает 256 записей вида `upgrade` — это
/// дерево нации-образца (Австрия, `importer::editor::UPGRADE_SAMPLE_NATION`),
/// включая сторожевой слот `null` (`country.script:3431`).
///
/// Тест доказывает три вещи разом:
///
/// 1. **распарсено** — все 255 боевых записей Австрии доехали до
///    `World::upgrade_defs` с ценой, временем, уровнем и панелью;
/// 2. **тип обработан** — у каждой записи `itype` попадает в ветку
///    [`sim::upgrade::apply`], а не в «прочее»;
/// 3. **эффект жив на РЕАЛЬНЫХ данных** — применение меняет состояние мира
///    сверх учётных списков (`done`/`enabled`/`inprogress`). Именно этот
///    пункт ловит урок `costpercent` из `docs/design/harness.md`: поле
///    прочитано, но эффекта нет.
mod inventory {
    use super::*;

    /// Мир на реальных данных: классы и дерево апгрейдов из `data::nation`.
    fn real_world() -> Option<World> {
        let units =
            sim::classgen::SpecDb::load(std::path::Path::new("../../extracted/units.ron")).ok()?;
        let blds =
            sim::classgen::BuildingDb::load(std::path::Path::new("../../extracted/buildings.ron"))
                .ok()?;
        let classes = sim::classgen::build(&units);
        let bclasses = sim::classgen::build_buildings(&blds);
        let defs = sim::classgen::build_upgrades(&bclasses, &classes);
        let mut w = World::new(2, Map::open(64, 64), classes)
            .with_building_classes(bclasses)
            .with_upgrades(defs)
            .with_upgrade_effects(sim::classgen::build_upgrade_effects());
        w.set_nation(0, 0);
        w.set_resources(0, [10_000_000; NUM_RESOURCES]);
        Some(w)
    }

    /// Учётная часть эффекта, которую ставит любой апгрейд; для проверки
    /// «эффект не мёртв» её нужно вычесть.
    fn strip_bookkeeping(w: &mut World) {
        w.clear_upgrade_state(0);
    }

    #[test]
    fn every_austrian_upgrade_is_parsed_and_alive() {
        let Some(base) = real_world() else {
            eprintln!("extracted/*.ron нет — тест пропущен");
            return;
        };
        let aus: Vec<UpgradeDef> = base
            .upgrade_defs
            .iter()
            .filter(|d| d.cid == 0)
            .cloned()
            .collect();
        // 255 записей = 256 реестра минус сторожевой слот `null`.
        assert_eq!(aus.len(), 255, "записей Австрии в ядре");

        // (1) распарсено: у всех непустая панель и осмысленное время.
        for d in &aus {
            assert!(!d.place.is_empty(), "{}: пустая панель", d.sid);
            assert!(d.time_frames > 0, "{}: время {}", d.sid, d.time_frames);
            assert!(d.level >= 1, "{}: уровень {}", d.sid, d.level);
            assert!(
                d.price.iter().all(|p| *p >= 0),
                "{}: отрицательная цена",
                d.sid
            );
        }

        // (2)+(3): применение меняет мир сверх учётных списков.
        let mut dead: Vec<&str> = Vec::new();
        // Пустой `enableunit` — эффект, мёртвый В ОРИГИНАЛЕ (спека §9.4): все
        // 20 слотов `sarrparam2` пусты, `_country_AddEnabled` не зовётся ни
        // разу, а разблокировка идёт требованием производства. Их «эффект» —
        // это флаг `done`, который мы и вычитаем; такой апгрейд обязан быть
        // ровно таким и никаким другим, поэтому проверяем условие, а не sid.
        let mut empty_enableunit: Vec<&str> = Vec::new();
        // Цели, которых в ядре нет. У оригинала это ветка `if (id>0)`: нет
        // объекта — нет эффекта. С кирпича N-K81 список пуст.
        let mut no_core_target: Vec<&str> = Vec::new();
        for d in &aus {
            let ix = upgrade::def_index(&base.upgrade_defs, 0, &d.sid).expect("индекс");
            let e = &base.upgrade_effects[ix as usize];
            assert_eq!(e.sid, d.sid, "таблицы эффектов и записей разъехались");
            if e.targets.iter().all(|t| t.is_empty()) && d.itype == upg_type::ENABLEUNIT {
                empty_enableunit.push(d.sid.as_str());
                continue;
            }
            let mut after = base.clone();
            if d.itype == upg_type::SINGLE_INSIDE {
                // Реальный паром и связь от XVIII века (country.script:3932-3939).
                let class = sim::classgen::class_index(&after.classes, &d.place).unwrap();
                let ferry = after.spawn(0, class, Map::tile_center(20, 20));
                let century = upgrade::def_index(&after.upgrade_defs, 0, "auscen.1").unwrap();
                upgrade::apply(&mut after, None, 0, century);
                assert_eq!(sim::transport::capacity(&after, ferry), 120); // unit.script:2043
                after.step(&[Command::UpgradeUnit {
                    units: vec![ferry],
                    upgrade: ix,
                }]);
                for _ in 1..d.ticks() {
                    after.step(&[]);
                }
                assert_eq!(sim::transport::capacity(&after, ferry), 320); // player.script:1953
                continue;
            }
            // Индивидуальные эффекты идут в ОБЪЕКТ, поэтому им нужен носитель:
            // берём здание нужной панели, если оно есть в классах.
            let bi = spawn_place(&mut after, &d.place);
            // Целям нужен живой представитель: `lifeperc` и `healing` правят
            // hp существующих объектов (player.script:1737-1744, 1878-1895).
            let spawned = spawn_targets(&mut after, e);
            let mut before = after.clone();
            strip_bookkeeping(&mut before);
            upgrade::apply(&mut after, bi, 0, ix);
            strip_bookkeeping(&mut after);
            if sim::snapshot::state_hash(&before) == sim::snapshot::state_hash(&after) {
                if !e.targets.iter().all(|t| t.is_empty()) && spawned == 0 {
                    no_core_target.push(d.sid.as_str());
                } else {
                    dead.push(d.sid.as_str());
                }
            }
        }
        assert!(dead.is_empty(), "апгрейды без эффекта: {dead:?}");
        // §9.4: пустых `enableunit` у Австрии ровно четыре — XVIII век,
        // фрегат (`aca.6`), многостволка (`aca.19`) и линкор (`aca.29`).
        // Список не зависит от того, доехал ли класс до ядра: у этих записей
        // ПУСТЫ сами слоты `sarrparam2`, то есть цели нет и в данных.
        assert_eq!(
            empty_enableunit,
            ["ausaca.19", "ausaca.29", "ausaca.6", "auscen.1"],
            "пустые enableunit"
        );
        // Список ПУСТ: с кирпича N-K81 водные классы в ядре есть, и цели
        // корабельных апгрейдов (`aca.28` скорость, `aca.30` время найма,
        // `aca.7` цена рыбацкой лодки, `eurpor.1` верфь, `ferry.1` паром)
        // резолвятся все до одной.
        assert!(
            no_core_target.is_empty(),
            "апгрейды, чьи цели не доехали до ядра: {no_core_target:?}"
        );
    }

    /// По одному живому представителю на каждую цель апгрейда; возвращает,
    /// сколько целей удалось создать.
    fn spawn_targets(w: &mut World, e: &sim::upgrade::UpgradeEffect) -> usize {
        let mut n = 0;
        for (i, sid) in e.targets.iter().enumerate() {
            // У `priceperc` слоты 13..18 — проценты, а не sid.
            if sid.is_empty() || i >= 13 {
                continue;
            }
            if let Some(c) = w.classes.iter().position(|c| c.sid == *sid) {
                let id = w.spawn(0, c as u16, sim::fx::V2::from_int(30 + n as i32, 30));
                // Раненым: `healing` клипуется по maxhp, на полном hp он
                // ничего не изменит (player.script:1885-1893).
                w.units[id.index as usize].hp = 1;
                n += 1;
                continue;
            }
            if let Some(c) = sim::classgen::building_index_for(&w.building_classes, 0, sid) {
                if w.place_building_forced(0, c, sim::fx::V2::from_int(40 + 4 * n as i32, 40))
                    .is_some()
                {
                    n += 1;
                }
            }
        }
        n
    }

    /// Здание-панель для индивидуального апгрейда; `None`, если такого класса
    /// в ядре нет.
    fn spawn_place(w: &mut World, place: &str) -> Option<usize> {
        let class = sim::classgen::building_index_for(&w.building_classes, 0, place)?;
        let id = w.place_building_forced(0, class, sim::fx::V2::from_int(20, 20))?;
        let bi = id.index as usize;
        w.buildings[bi].built = true;
        Some(bi)
    }
}

// ---- §6: формулы поклассовых статов -------------------------------------

/// Мир на реальных данных с деревом апгрейдов Австрии — для точечных
/// проверок формул.
fn real_upgrade_world() -> Option<World> {
    let units =
        sim::classgen::SpecDb::load(std::path::Path::new("../../extracted/units.ron")).ok()?;
    let blds =
        sim::classgen::BuildingDb::load(std::path::Path::new("../../extracted/buildings.ron"))
            .ok()?;
    let classes = sim::classgen::build(&units);
    let bclasses = sim::classgen::build_buildings(&blds);
    let defs = sim::classgen::build_upgrades(&bclasses, &classes);
    let mut w = World::new(3, Map::open(64, 64), classes)
        .with_building_classes(bclasses)
        .with_upgrades(defs)
        .with_upgrade_effects(sim::classgen::build_upgrade_effects());
    w.set_nation(0, 0);
    w.set_resources(0, [10_000_000; NUM_RESOURCES]);
    Some(w)
}

/// `protection[kind] += Round(value)` (player.script:1790-1800) — СЛОЖЕНИЕ,
/// а не умножение, и от ТЕКУЩЕГО значения. Ветка защиты пикинёра Австрии даёт
/// +1, +1, +2, +1, +1, +2 (country.script:977, 2108) — суммарно +8 по пике,
/// сабле и стреле; прочие виды урона не трогаются.
#[test]
fn protection_upgrades_add_up_on_the_same_class() {
    let Some(mut w) = real_upgrade_world() else {
        eprintln!("extracted/*.ron нет — тест пропущен");
        return;
    };
    let cls = w
        .classes
        .iter()
        .position(|c| c.sid == "pikeman")
        .expect("класс pikeman") as u16;
    let base = w.classes[cls as usize].protection;
    for n in 1..=6 {
        let sid = format!("ausbar.pikeman.2.{n}");
        let ix = upgrade::def_index(&w.upgrade_defs, 0, &sid).expect("индекс");
        upgrade::apply(&mut w, None, 0, ix);
    }
    let got = |k: u8| upgrade::protection_of(&w, 0, false, cls, k);
    assert_eq!(got(sim::class::KIND_PIKE), base[0] + 8);
    assert_eq!(got(sim::class::KIND_SWORD), base[1] + 8);
    assert_eq!(got(sim::class::KIND_ARROW), base[4] + 8);
    assert_eq!(
        got(sim::class::KIND_BULLET),
        base[2],
        "пуля в ветке защиты пикинёра не участвует (country.script:899-904)"
    );
    // У ДРУГОГО игрока статы остались базовыми: objbase — на игрока.
    assert_eq!(upgrade::protection_of(&w, 1, false, cls, 0), base[0]);
}

/// `damage = floor((damageinit + damagestatic) * (1 + damagepercent/100))`
/// (player.script:1765, 1783): сначала сложение, потом процент, потом пол.
/// Ветка урона мушкетёра Австрии — `damage` (`+1,+1,+1,+2,+2,+2` по пуле,
/// country.script:1073), академия `.12`-`.15` — `damageperc` (10+10+15+25 %,
/// country.script:3555-3561).
#[test]
fn damage_static_then_percent_then_floor() {
    let Some(mut w) = real_upgrade_world() else {
        eprintln!("extracted/*.ron нет — тест пропущен");
        return;
    };
    let cls = w
        .classes
        .iter()
        .position(|c| c.sid == "musketeeraus")
        .expect("класс musketeeraus") as u16;
    let base = 10; // условный ствол: формула проверяется на числах, не на данных
    let mut stat = 0i64;
    for n in 1..=6 {
        let sid = format!("ausbar.musketeeraus.1.{n}");
        let Some(ix) = upgrade::def_index(&w.upgrade_defs, 0, &sid) else {
            continue;
        };
        stat += w.upgrade_defs[ix as usize].value;
        upgrade::apply(&mut w, None, 0, ix);
    }
    let after_static = upgrade::damage_of(&w, 0, false, cls, sim::class::KIND_BULLET, base);
    assert_eq!(i64::from(after_static), i64::from(base) + stat);
    // Проценты академии складываются между собой, а не перемножаются.
    let mut pct = 0i64;
    for n in [12, 13, 14, 15] {
        let sid = format!("ausaca.{n}");
        let ix = upgrade::def_index(&w.upgrade_defs, 0, &sid).expect("индекс");
        pct += w.upgrade_defs[ix as usize].value;
        upgrade::apply(&mut w, None, 0, ix);
    }
    assert_eq!(pct, 60, "10+10+15+25 (country.script:3555-3561)");
    let expect = ((i64::from(base) + stat) * (100 + pct)) / 100;
    assert_eq!(
        i64::from(upgrade::damage_of(
            &w,
            0,
            false,
            cls,
            sim::class::KIND_BULLET,
            base
        )),
        expect
    );
}

/// `lifeperc` умножает ТЕКУЩИЙ maxhp, а не базовый: два применения `+50 %`
/// дают ×2.25, а не ×2 (player.script:1748).
#[test]
fn life_percent_compounds_on_the_current_value() {
    let Some(mut w) = real_upgrade_world() else {
        eprintln!("extracted/*.ron нет — тест пропущен");
        return;
    };
    // `ausaca.18` — `lifeperc 50` артиллерии (country.script:3586).
    let ix = upgrade::def_index(&w.upgrade_defs, 0, "ausaca.18").expect("индекс");
    let e = w.upgrade_effects[ix as usize].clone();
    let Some(sid) = e.targets.iter().find(|t| !t.is_empty()) else {
        panic!("у ausaca.18 нет целей");
    };
    let Some(cls) = w.classes.iter().position(|c| c.sid == *sid) else {
        eprintln!("класс {sid} до ядра не доехал — тест пропущен");
        return;
    };
    let cls = cls as u16;
    let base = w.classes[cls as usize].maxhp;
    upgrade::apply(&mut w, None, 0, ix);
    assert_eq!(upgrade::maxhp_of(&w, 0, false, cls), (base * 3 + 1) / 2);
    let once = upgrade::maxhp_of(&w, 0, false, cls);
    upgrade::apply(&mut w, None, 0, ix);
    assert_eq!(
        upgrade::maxhp_of(&w, 0, false, cls),
        (once * 3 + 1) / 2,
        "второй раз считается от уже поднятого"
    );
}

/// `priceperc`: проценты лежат НЕ в `value`, а в хвостовых слотах
/// `sarrparam2[12+res]` (country.script:3759-3761, читает
/// player.script:1833-1843). `value = 35` там только ради подсказки
/// (`cValueForTooltip`, country.script:3757) и в формуле не участвует.
///
/// `ausart.cannon.1.1` — минус 25 % по дереву, золоту и железу у пушки;
/// цена считается от ТЕКУЩЕЙ, поэтому три уровня подряд дают 0.75³.
#[test]
fn price_percent_comes_from_the_tail_slots_and_compounds() {
    let Some(mut w) = real_upgrade_world() else {
        eprintln!("extracted/*.ron нет — тест пропущен");
        return;
    };
    let cls = w
        .classes
        .iter()
        .position(|c| c.sid == "cannon")
        .expect("класс cannon") as u16;
    let base = w.classes[cls as usize].price;
    let price = |w: &World| {
        upgrade::obj_base(w, 0, (false, cls))
            .map(|m| m.price)
            .unwrap_or(base)
    };
    let ix = upgrade::def_index(&w.upgrade_defs, 0, "ausart.cannon.1.1").expect("индекс");
    assert_eq!(
        w.upgrade_defs[ix as usize].value, 35,
        "value — только для подсказки (country.script:3757)"
    );
    let pct = &w.upgrade_effects[ix as usize].targets;
    assert_eq!(pct.first().map(String::as_str), Some("cannon"));
    for slot in [14usize, 16, 17] {
        assert_eq!(
            pct.get(slot).map(String::as_str),
            Some("-25"),
            "слот {slot} (country.script:3759-3761)"
        );
    }
    assert_eq!(pct.get(13).map(String::as_str), Some(""), "еду не трогают");
    // И не тронули бы, даже будь слот 13 заполнен: цикл оригинала начинается
    // с `j := 1` (player.script:1839).
    assert_eq!(sim::class::NUM_RESOURCES, 6);
    assert_eq!(
        pct.get(15).map(String::as_str),
        Some(""),
        "камень не трогают"
    );
    upgrade::apply(&mut w, None, 0, ix);
    let after = price(&w);
    // Порядок ресурсов ядра: еда, дерево, камень, золото, железо, уголь.
    let round75 = |v: i64| (v * 3 + 2) / 4; // Round(v*0.75), половина — от нуля
    assert_eq!(after[1], round75(base[1]), "дерево -25 %");
    assert_eq!(after[3], round75(base[3]), "золото -25 %");
    assert_eq!(after[4], round75(base[4]), "железо -25 %");
    assert_eq!(after[0], base[0], "еда не трогается: слот 13 пуст");
    assert_eq!(after[2], base[2], "камень не трогается: слот 15 пуст");
    assert_eq!(after[5], base[5], "уголь не трогается: слот 18 пуст");
    // Второй уровень считает от УЖЕ удешевлённой цены.
    let ix2 = upgrade::def_index(&w.upgrade_defs, 0, "ausart.cannon.1.2").expect("индекс");
    upgrade::apply(&mut w, None, 0, ix2);
    assert_eq!(price(&w)[3], round75(after[3]));
}

/// `ausaca.7` — минус 85 % ДЕРЕВА рыбацкой лодке (country.script:3512-3513).
#[test]
fn academy_seven_cuts_wood_by_eighty_five_percent() {
    let Some(mut w) = real_upgrade_world() else {
        eprintln!("extracted/*.ron нет — тест пропущен");
        return;
    };
    let ix = upgrade::def_index(&w.upgrade_defs, 0, "ausaca.7").expect("ausaca.7");
    assert_eq!(
        w.upgrade_effects[ix as usize]
            .targets
            .get(14)
            .map(String::as_str),
        Some("-85"),
        "процент дерева лежит в слоте 12+wood = 14"
    );
    let sid = w.upgrade_effects[ix as usize].targets[0].clone();
    assert_eq!(sid, "fishboat");
    let Some(cls) = w.classes.iter().position(|c| c.sid == sid) else {
        eprintln!("класс {sid} до ядра не доехал — тест пропущен");
        return;
    };
    let cls = cls as u16;
    let base = w.classes[cls as usize].price;
    upgrade::apply(&mut w, None, 0, ix);
    let after = upgrade::obj_base(&w, 0, (false, cls))
        .expect("запись objbase")
        .price;
    assert_eq!(after[1], (base[1] * 15 + 50) / 100, "дерево × 0.15");
    assert_eq!(after[3], base[3], "золото не трогается");
}

/// `buildtimeperc`: множитель `1 + value/(100*100000)` (player.script:1845-1848).
/// `aca.10` = −7500000 → ×0.25 всем зданиям, `bla.3` = −3333333 → ×0.6666667
/// кавалерии (спека §12.4).
#[test]
fn buildtime_scale_matches_the_script_divisor() {
    let Some(mut w) = real_upgrade_world() else {
        eprintln!("extracted/*.ron нет — тест пропущен");
        return;
    };
    let aca10 = upgrade::def_index(&w.upgrade_defs, 0, "ausaca.10").expect("ausaca.10");
    assert_eq!(w.upgrade_defs[aca10 as usize].value, -7_500_000);
    let bld = sim::classgen::building_index_for(&w.building_classes, 0, "ausbar").expect("ausbar");
    upgrade::apply(&mut w, None, 0, aca10);
    let m = upgrade::obj_base(&w, 0, (true, bld)).expect("запись objbase здания");
    assert_eq!(
        m.buildtime_scale,
        Fx::ONE / 4,
        "×0.25 (country.script:3530)"
    );

    let bla3 = upgrade::def_index(&w.upgrade_defs, 0, "ausbla.3").expect("ausbla.3");
    assert_eq!(w.upgrade_defs[bla3 as usize].value, -3_333_333);
    let e = w.upgrade_effects[bla3 as usize].clone();
    let sid = e
        .targets
        .iter()
        .find(|t| !t.is_empty())
        .expect("цели bla.3");
    let cls = w.classes.iter().position(|c| c.sid == *sid).expect("класс") as u16;
    upgrade::apply(&mut w, None, 0, bla3);
    let got = upgrade::obj_base(&w, 0, (false, cls))
        .expect("запись")
        .buildtime_scale;
    // 1 − 3333333/10^7 = 0.6666667
    assert_eq!(
        got,
        Fx::ONE - Fx::from_num(3_333_333) / Fx::from_num(10_000_000)
    );
}

/// `healing` считает потолок по `objbase` ИГРОКА и имеет гейт `hp < maxhp`
/// (player.script:1887-1892). Без них лечение ПОСЛЕ `lifeperc` отнимало бы
/// здоровье: объект с hp 150 и базовым потолком 100 клипался бы до 100.
#[test]
fn healing_after_life_percent_never_takes_hp_away() {
    let Some(mut w) = real_upgrade_world() else {
        eprintln!("extracted/*.ron нет — тест пропущен");
        return;
    };
    // `aca.18` — lifeperc 50 артиллерии (country.script:3586), `aca.21` —
    // healing 25 ей же (:3607). Это единственная пара в шиппящихся данных,
    // где потолок и лечение сходятся на одном классе: `aca.26` лечит пехоту
    // и конницу, а lifeperc там нет вовсе.
    let life = upgrade::def_index(&w.upgrade_defs, 0, "ausaca.18").expect("ausaca.18");
    let heal = upgrade::def_index(&w.upgrade_defs, 0, "ausaca.21").expect("ausaca.21");
    let sid = w.upgrade_effects[life as usize]
        .targets
        .iter()
        .find(|t| !t.is_empty())
        .cloned()
        .expect("цели aca.18");
    let Some(cls) = w.classes.iter().position(|c| c.sid == sid) else {
        eprintln!("класс {sid} до ядра не доехал — тест пропущен");
        return;
    };
    let cls = cls as u16;
    let base = w.classes[cls as usize].maxhp;
    let id = w.spawn(0, cls, sim::fx::V2::from_int(20, 20));
    let ui = id.index as usize;
    assert_eq!(w.units[ui].hp, base);

    upgrade::apply(&mut w, None, 0, life);
    let raised = upgrade::maxhp_of(&w, 0, false, cls);
    assert_eq!(raised, (base * 3 + 1) / 2);
    // Живому объекту hp подняли тем же множителем (player.script:1745).
    assert_eq!(w.units[ui].hp, (base * 3 + 1) / 2);

    // Лечение на полном здоровье НИЧЕГО не делает — и главное, не режет.
    let before = w.units[ui].hp;
    upgrade::apply(&mut w, None, 0, heal);
    assert_eq!(w.units[ui].hp, before, "гейт hp<maxhp (player.script:1888)");
    assert!(
        before > base,
        "потолок класса ниже текущего hp — ловушка снята"
    );

    // Раненого лечит на 25 % ПОДНЯТОГО потолка, а не базового
    // (`aca.21` value = 25, country.script:3607).
    assert_eq!(w.upgrade_defs[heal as usize].value, 25);
    w.units[ui].hp = 1;
    upgrade::apply(&mut w, None, 0, heal);
    let add = (raised + 2) / 4; // Round(raised*0.25)
    assert_eq!(w.units[ui].hp, (1 + add).min(raised));
    assert!(
        add > (base + 2) / 4,
        "прибавка считается от поднятого потолка {raised}, а не от базового {base}"
    );
}

// ---- §10.3: множители доезжают до продукта -------------------------------

/// Синтетическая запись поверх реального дерева: `apply` сверяет запись
/// эффекта с записью апгрейда по (cid, sid), поэтому кладём обе в один хвост.
fn push_def(
    w: &mut World,
    sid: &str,
    itype: u8,
    value: i64,
    kinds: [u8; 3],
    targets: &[&str],
) -> u16 {
    let d = def(sid, "ausaca", itype, value, [0; NUM_RESOURCES]);
    w.upgrade_defs.push(d);
    w.upgrade_effects.push(sim::upgrade::UpgradeEffect {
        cid: 0,
        sid: sid.into(),
        tooltip_type: 0,
        weapon_kinds: kinds,
        targets: targets.iter().map(|s| (*s).to_string()).collect(),
    });
    (w.upgrade_defs.len() - 1) as u16
}

fn class_ix(w: &World, sid: &str) -> u16 {
    w.classes
        .iter()
        .position(|c| c.sid == sid)
        .unwrap_or_else(|| panic!("нет класса {sid}")) as u16
}

/// `priceperc` доезжает до ЦЕНЫ НАЙМА (`_unit_GetCostByID`,
/// unit.script:5683-5688 читает `objbase.price`, а не стат класса).
///
/// Пушка стоит 250 дерева / 400 золота / 400 железа (unit.script:1700-1703),
/// `ausart.cannon.1.1` даёт −25 % по этим трём ресурсам
/// (country.script:3759-3761). Округление на КАЖДОМ шаге и от ТЕКУЩЕЙ цены:
/// 250 → 188 → 141, а не 250 → 141 через 0.5625.
#[test]
fn price_percent_reaches_the_hire_price() {
    let Some(mut w) = real_upgrade_world() else {
        eprintln!("extracted/*.ron нет — тест пропущен");
        return;
    };
    let cannon = class_ix(&w, "cannon");
    assert_eq!(
        sim::production::unit_cost(&w, 0, cannon),
        [0, 250, 0, 400, 400, 0],
        "цена пушки до апгрейдов (unit.script:1700-1703)"
    );
    let ix1 = upgrade::def_index(&w.upgrade_defs, 0, "ausart.cannon.1.1").expect("уровень 1");
    upgrade::apply(&mut w, None, 0, ix1);
    assert_eq!(
        sim::production::unit_cost(&w, 0, cannon),
        [0, 188, 0, 300, 300, 0],
        "Round(250*0.75)=188, Round(400*0.75)=300"
    );
    let ix2 = upgrade::def_index(&w.upgrade_defs, 0, "ausart.cannon.1.2").expect("уровень 2");
    upgrade::apply(&mut w, None, 0, ix2);
    assert_eq!(
        sim::production::unit_cost(&w, 0, cannon),
        [0, 141, 0, 225, 225, 0],
        "второй уровень считает от 188/300, а не от 250/400"
    );
    // У соседа по столу цена осталась базовой: `objbase` — на игрока.
    assert_eq!(
        sim::production::unit_cost(&w, 1, cannon),
        [0, 250, 0, 400, 400, 0]
    );
}

/// `buildtimeperc` доезжает до ЧАСОВ НАЙМА
/// (`deltabuildtime := deltatime/objbase.buildtime`,
/// building.inc/doprogressorders.inc:221).
///
/// Пушка нанимается 2400 кадров = 1500 тиков (unit.script:1698),
/// `ausart.cannon.2.1` — `-2500000`, то есть ×0.75 (country.script:3783).
#[test]
fn build_time_percent_reaches_the_hire_clock() {
    let Some(mut w) = real_upgrade_world() else {
        eprintln!("extracted/*.ron нет — тест пропущен");
        return;
    };
    let cannon = class_ix(&w, "cannon");
    assert_eq!(sim::production::hire_ticks_for(&w, 0, cannon), 1500);
    let ix1 = upgrade::def_index(&w.upgrade_defs, 0, "ausart.cannon.2.1").expect("уровень 1");
    assert_eq!(w.upgrade_defs[ix1 as usize].value, -2_500_000);
    upgrade::apply(&mut w, None, 0, ix1);
    assert_eq!(
        sim::production::hire_ticks_for(&w, 0, cannon),
        1125,
        "1500 × 0.75"
    );
    let ix2 = upgrade::def_index(&w.upgrade_defs, 0, "ausart.cannon.2.2").expect("уровень 2");
    upgrade::apply(&mut w, None, 0, ix2);
    assert_eq!(
        sim::production::hire_ticks_for(&w, 0, cannon),
        844,
        "1500 × 0.5625 = 843.75, вверх до тика"
    );
    assert_eq!(sim::production::hire_ticks_for(&w, 1, cannon), 1500);
}

/// `attrangeperc` доезжает до ДАЛЬНОСТИ ствола (`objbase.weapon[i].radiusmax`
/// читают `_unit_GetMaxAttackRadius`, unit.script:304, и выбор ствола,
/// unit.script:6357).
///
/// `ausaca.16` — +5 % (country.script:3564) КАЖДОМУ включённому стволу
/// (player.script:1860-1867): у пушки их два — ядро 2160 px = 40.5 тайла и
/// картечь 450 px = 8.4375 тайла (unit.script:1701, 1707).
#[test]
fn att_range_percent_reaches_every_enabled_weapon() {
    let Some(mut w) = real_upgrade_world() else {
        eprintln!("extracted/*.ron нет — тест пропущен");
        return;
    };
    let cannon = class_ix(&w, "cannon");
    let base: Vec<Fx> = w.classes[cannon as usize]
        .slots()
        .iter()
        .map(|s| s.range_max)
        .collect();
    assert_eq!(base.len(), 2, "у пушки два ствола");
    assert_eq!(base[0], Fx::from_num(2160 * 3) / Fx::from_num(160));
    let ix = upgrade::def_index(&w.upgrade_defs, 0, "ausaca.16").expect("ausaca.16");
    assert_eq!(w.upgrade_defs[ix as usize].value, 5);
    upgrade::apply(&mut w, None, 0, ix);
    let scale = Fx::ONE + Fx::from_num(5) / Fx::from_num(100);
    for (slot, was) in base.iter().enumerate() {
        let got = upgrade::weapon_of(&w, 0, cannon, slot as u8)
            .expect("ствол")
            .range_max;
        assert_eq!(got, *was * scale, "ствол {slot}");
    }
    assert_eq!(
        upgrade::max_attack_radius_of(&w, 0, cannon),
        base[0] * scale,
        "_unit_GetMaxAttackRadius тоже читает objbase"
    );
    assert_eq!(
        upgrade::weapon_of(&w, 1, cannon, 0)
            .expect("ствол")
            .range_max,
        base[0],
        "соседу дальность не подняли"
    );
}

/// `attdispertionperc` доезжает до РАЗБРОСА (`objbase.weapon[i].dispertion`
/// читает `_weapon_CalcShotDispertion`, unit.script:5300, 11527).
/// `ausaca.20` — −35 % (country.script:3597).
#[test]
fn att_dispertion_percent_reaches_the_shot() {
    let Some(mut w) = real_upgrade_world() else {
        eprintln!("extracted/*.ron нет — тест пропущен");
        return;
    };
    let cannon = class_ix(&w, "cannon");
    let base = w.classes[cannon as usize].slots()[0].dispersion;
    assert!(base > Fx::ZERO, "у ядра пушки есть разброс");
    let ix = upgrade::def_index(&w.upgrade_defs, 0, "ausaca.20").expect("ausaca.20");
    assert_eq!(w.upgrade_defs[ix as usize].value, -35);
    upgrade::apply(&mut w, None, 0, ix);
    let scale = Fx::ONE - Fx::from_num(35) / Fx::from_num(100);
    assert_eq!(
        upgrade::weapon_of(&w, 0, cannon, 0)
            .expect("ствол")
            .dispersion,
        base * scale
    );
}

/// `attpauseperc` доезжает до ПАУЗЫ, но только у ствола вида `iarrparam1[0]`
/// (player.script:1851-1857) — вот та грануляция, которой поклассовый
/// множитель не даёт.
///
/// Проверяется на пушке: у неё два ствола ОДНОЙ длительности (350 кадров =
/// 219 тиков, unit.script:1703, 1707), но разных видов — ядро и картечь.
/// Величина −30 взята у `<csid>aca.31` (country.script:3664).
#[test]
fn att_pause_percent_touches_only_the_named_weapon_kind() {
    let Some(mut w) = real_upgrade_world() else {
        eprintln!("extracted/*.ron нет — тест пропущен");
        return;
    };
    let cannon = class_ix(&w, "cannon");
    let base: Vec<u16> = w.classes[cannon as usize]
        .slots()
        .iter()
        .map(|s| s.pause_ticks)
        .collect();
    assert_eq!(base, vec![219, 219], "350 кадров × 20/32");
    assert_eq!(
        w.classes[cannon as usize].slots()[0].kind,
        sim::class::KIND_CANNONBALL
    );
    assert_eq!(
        w.classes[cannon as usize].slots()[1].kind,
        sim::class::KIND_CANNISTER
    );

    // `gc_obj_weapon_kind_cannonball` = 7 (dmscript.global:279-288).
    let ix = push_def(
        &mut w,
        "zzz.cannonball",
        upg_type::ATTPAUSEPERC,
        -30,
        [7, 0, 0],
        &["cannon"],
    );
    upgrade::apply(&mut w, None, 0, ix);
    assert_eq!(
        upgrade::weapon_of(&w, 0, cannon, 0)
            .expect("ядро")
            .pause_ticks,
        153,
        "Round(219*0.7) = 153"
    );
    assert_eq!(
        upgrade::weapon_of(&w, 0, cannon, 1)
            .expect("картечь")
            .pause_ticks,
        219,
        "картечь — другой вид, её пауза не трогается"
    );

    // Вид, которого у пушки нет вовсе: не меняется ни один ствол.
    let ix = push_def(
        &mut w,
        "zzz.bullet",
        upg_type::ATTPAUSEPERC,
        -30,
        [3, 0, 0],
        &["cannon"],
    );
    upgrade::apply(&mut w, None, 0, ix);
    assert_eq!(
        upgrade::weapon_of(&w, 0, cannon, 0)
            .expect("ядро")
            .pause_ticks,
        153
    );
    assert_eq!(
        upgrade::weapon_of(&w, 0, cannon, 1)
            .expect("картечь")
            .pause_ticks,
        219
    );
}

/// `speedperc` доезжает до ДВИЖЕНИЯ. Величина 40 — у `<csid>aca.28`
/// (country.script:3639); настоящая его цель — корабли, здесь запись
/// синтетическая (драгун), а число из таблицы.
///
/// Апгрейд правит не скорость, а ИНТЕРВАЛ шага, и правит целыми
/// миллисекундами: `MoveStepInterval := Floor(25*0.714286) = 17`
/// (`player.script:1932` + `units/unit.inc/initial.inc:234`), то есть шаг
/// ускоряется в 25/17, а не в 1.4 раза — спека `naval.md` §13.2.
#[test]
fn speed_percent_reaches_movement() {
    let Some(mut w) = real_upgrade_world() else {
        eprintln!("extracted/*.ron нет — тест пропущен");
        return;
    };
    let dragoon = class_ix(&w, "dragoon");
    let base = w.classes[dragoon as usize].speed;
    // 25/17 — не 1.4: интервал шага округляется ВНИЗ до целых миллисекунд.
    let gain = Fx::from_num(25) / Fx::from_num(17);

    let walked = |w: &mut World| -> Fx {
        let id = w.spawn(0, dragoon, sim::fx::V2::from_int(10, 10));
        let from = w.units[id.index as usize].pos;
        w.step(&[Command::Move {
            units: vec![id],
            goal: sim::fx::V2::from_int(40, 10),
            attack: false,
            dir: sim::fx::V2::ZERO,
        }]);
        for _ in 0..20 {
            w.step(&[]);
        }
        (w.units[id.index as usize].pos - from).len()
    };
    let slow = walked(&mut w);
    let ix = push_def(
        &mut w,
        "zzz.speed",
        upg_type::SPEEDPERC,
        40,
        [0; 3],
        &["dragoon"],
    );
    upgrade::apply(&mut w, None, 0, ix);
    assert_eq!(upgrade::speed_of(&w, 0, dragoon), base * gain);
    assert_eq!(
        upgrade::speed_of(&w, 1, dragoon),
        base,
        "соседа апгрейд не разогнал"
    );
    let fast = walked(&mut w);
    assert!(
        fast > slow,
        "за те же 20 тиков разогнанный драгун прошёл {fast}, а обычный {slow}"
    );
}

/// Мир из [`world`] плюс параллельная таблица эффектов: без неё у апгрейда
/// нет ни целей, ни видов урона.
fn world_with_effects(
    defs: Vec<UpgradeDef>,
    effects: Vec<sim::upgrade::UpgradeEffect>,
    buildings: Vec<BuildingClass>,
) -> World {
    let mut w = world(defs, buildings);
    w = w.with_upgrade_effects(effects);
    w.set_resources(0, [1_000_000; NUM_RESOURCES]);
    w
}

fn effect(sid: &str, targets: &[&str]) -> sim::upgrade::UpgradeEffect {
    sim::upgrade::UpgradeEffect {
        cid: 0,
        sid: sid.into(),
        tooltip_type: 0,
        weapon_kinds: [0; 3],
        targets: targets.iter().map(|s| (*s).to_string()).collect(),
    }
}

/// `buildtimeperc` доезжает до СТРОЙКИ КРЕСТЬЯНАМИ: удар молотком считается
/// `delta := gc_buildtime_progressperhit/objbase.buildtime` и
/// `deltahp := round(maxhp*delta)` (onaclanimationreachedconstruct.inc:27-34),
/// то есть множитель делит ОБА числа.
///
/// Эталон замера без апгрейда — мельница `eurmil` (20000 hp, `buildtime` 300):
/// 77 hp за удар, 260 ударов, 2227 тиков
/// (`construction.rs::mill_needs_260_hits_at_measured_period`,
/// `docs/spec/build-by-peasants.md:249-282`). `<csid>aca.10` даёт
/// `-7500000`, то есть ×0.25 (country.script:3530): удар становится
/// `round(20000·23/1500) = 307` hp, а ударов нужно
/// `ceil((20000−10)/307) = 66`.
#[test]
fn build_time_percent_reaches_peasant_construction() {
    let mill = || {
        let mut c = BuildingClass::simple("eurmil", 20_000, Footprint::rect(4, 4));
        c.price = [0, 30, 150, 0, 0, 0];
        c.buildtime = 300;
        c.build_ticks = 1875;
        c
    };
    let build = |upgraded: bool| -> (u32, u32) {
        let defs = vec![def(
            "ausaca.10",
            "ausaca",
            upg_type::BUILDTIMEPERC,
            -7_500_000,
            [0; NUM_RESOURCES],
        )];
        let mut w = world_with_effects(defs, vec![effect("ausaca.10", &["eurmil"])], vec![mill()]);
        if upgraded {
            let ix = ix(&w, "ausaca.10");
            upgrade::apply(&mut w, None, 0, ix);
            assert_eq!(
                upgrade::buildtime_scale_of(&w, 0, true, 0),
                Fx::ONE / 4,
                "×0.25 (country.script:3530)"
            );
        }
        w.step(&[Command::Construct {
            owner: 0,
            class: 0,
            pos: Map::tile_center(20, 20),
            builders: Vec::new(),
        }]);
        let (i, b) = w
            .buildings
            .iter()
            .enumerate()
            .rev()
            .find(|(_, b)| b.alive)
            .expect("фундамент");
        let id = sim::BuildingId {
            index: i as u32,
            generation: b.generation,
        };
        let point = w
            .building(id)
            .unwrap()
            .builder_point(&w.building_classes[0], 0)
            .unwrap();
        let p = w.spawn(0, 0, point);
        w.step(&[Command::Build {
            units: vec![p],
            target: id,
        }]);
        let mut hits = 0u32;
        let mut ticks = 0u32;
        let mut hp = w.building(id).map(|b| b.hp).unwrap_or(0);
        while w.building(id).map(|b| !b.built).unwrap_or(false) {
            w.step(&[]);
            ticks += 1;
            let now = w.building(id).map(|b| b.hp).unwrap_or(20_000);
            if now != hp {
                hits += 1;
                hp = now;
            }
            assert!(ticks < 5000, "мельница не достроилась");
        }
        (hits, ticks)
    };
    assert_eq!(build(false), (260, 2227), "эталон без апгрейда");
    assert_eq!(
        build(true),
        (66, 566),
        "ceil((20000-10)/307) ударов по периоду 137/16 тика"
    );
}

/// `priceperc` доезжает и до ЦЕНЫ ЗДАНИЯ: `_unit_GetCostByID` один на юнитов
/// и здания (unit.script:5656-5690). В шиппящихся данных таких записей нет
/// (все `priceperc` бьют по юнитам и кораблям), поэтому запись синтетическая,
/// а процент — −25 % из артиллерийской лестницы (country.script:3759-3761).
#[test]
fn price_percent_reaches_building_cost() {
    let mut c = BuildingClass::simple("eurmil", 20_000, Footprint::rect(4, 4));
    c.price = [0, 30, 150, 0, 0, 0];
    let defs = vec![def(
        "ausaca.99",
        "ausaca",
        upg_type::PRICEPERC,
        0,
        [0; NUM_RESOURCES],
    )];
    // Слоты 13..18 — проценты по ресурсам: 14 = дерево, 15 = камень.
    let mut e = effect("ausaca.99", &["eurmil"]);
    e.targets.resize(19, String::new());
    e.targets[14] = "-25".into();
    e.targets[15] = "-25".into();
    let mut w = world_with_effects(defs, vec![e], vec![c]);
    assert_eq!(
        sim::construction::building_cost(&w, 0, 0),
        [0, 30, 150, 0, 0, 0]
    );
    let ix = ix(&w, "ausaca.99");
    upgrade::apply(&mut w, None, 0, ix);
    assert_eq!(
        sim::construction::building_cost(&w, 0, 0),
        [0, 23, 113, 0, 0, 0],
        "Round(30*0.75)=23 (22.5 — от нуля), Round(150*0.75)=113 (112.5)"
    );
}

/// Пауза из `objbase` доезжает до БОЯ, и доезжает ПОКЛАССОВО-ПОИГРОЦКИ.
///
/// Два пикинёра одного класса дерутся друг с другом; апгрейд `attpauseperc`
/// −30 (величина `<csid>aca.31`, country.script:3664, вид урона — `pike`,
/// `gc_obj_weapon_kind_pike = 1`) выдан ТОЛЬКО игроку 0. Пауза пики — 12 тиков
/// (в скрипте `pause = 0`, unit.script:632, темп задаёт цикл `attack0` из 15
/// кадров × 41 мс, кирпичи N-K26 и N-K139), после апгрейда
/// `Round(12·0.7) = 8` (8.4).
///
/// Этот тест — единственный, который видит `objbase` глазами `combat::attack`,
/// а не через [`sim::upgrade::weapon_of`]: если вернуть чтение статов класса
/// напрямую, он краснеет.
#[test]
fn att_pause_percent_reaches_the_combat_cooldown() {
    let defs = vec![def(
        "ausaca.31",
        "ausaca",
        upg_type::ATTPAUSEPERC,
        -30,
        [0; NUM_RESOURCES],
    )];
    let mut e = effect("ausaca.31", &["pikeman"]);
    e.weapon_kinds = [1, 0, 0];
    let mut w = World::new(2, Map::open(64, 64), sim::scenario::m1_classes())
        .with_upgrades(defs)
        .with_upgrade_effects(vec![e]);
    assert_eq!(w.classes[0].sid, "pikeman");
    assert_eq!(w.classes[0].slots()[0].pause_ticks, 12);
    let ix = upgrade::def_index(&w.upgrade_defs, 0, "ausaca.31").expect("ausaca.31");
    upgrade::apply(&mut w, None, 0, ix);

    let a = w.spawn(0, 0, sim::fx::V2::from_int(20, 20));
    let b = w.spawn(1, 0, sim::fx::V2::from_int(21, 20));
    let (ai, bi) = (a.index as usize, b.index as usize);
    let (mut max_a, mut max_b) = (0u16, 0u16);
    for _ in 0..200 {
        w.step(&[]);
        max_a = max_a.max(w.units[ai].cooldown);
        max_b = max_b.max(w.units[bi].cooldown);
    }
    assert_eq!(max_a, 8, "Round(12*0.7) — пауза игрока с апгрейдом");
    assert_eq!(max_b, 12, "у соседа пауза осталась классовой");
}
