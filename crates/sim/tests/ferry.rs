//! Море, второй слой — десант (кирпич N-K81b, спека `docs/spec/naval.md` §6 и
//! §8 п. 10): аппарель, посадка, выгрузка, утопление, гибель гружёного парома.
//!
//! Планка сверки — **data**: числа берутся из оригинала со ссылкой
//! `файл:строка` (пути от `data\` Steam-копии), допуск ноль.

use sim::class::{UnitClass, MEDIA_WATER};
use sim::map::{Layer, TAG_WATER};
use sim::scenario::{m1_classes, CLASS_PIKEMAN};
use sim::transport::{self, OPEN_TRAP_TICKS};
use sim::upgrade::{self, upg_type};
use sim::world::Order;
use sim::{Command, Fx, Map, UnitId, World, NUM_RESOURCES, V2};

/// Индекс класса парома в наборе тестов ([`classes`]).
const CLASS_FERRY: u16 = 6;
/// Индекс класса фрегата (для обломков) — [`classes`].
const CLASS_FRIGATE: u16 = 7;
/// Индекс рыболовного бота — [`classes`].
const CLASS_FISHBOAT: u16 = 8;

fn px(v: i64) -> Fx {
    Fx::from_num(v * 3) / 160
}

fn ratio(n: i64, d: i64) -> Fx {
    Fx::from_num(n) / Fx::from_num(d)
}

/// Водный корпус на базе пикинёра: без оружия, `media = water`, скорость и
/// доворот фрегата (`refspeed.acl:124-129`, `refunit.prop:191`),
/// `rotatespeed = gc_obj_rotatespeed_ships = 2` (dmscript.global:628) →
/// `2 × 2.225 = 4.45` °/тик.
fn hull(sid: &str) -> UnitClass {
    let mut c = m1_classes()[CLASS_PIKEMAN as usize].clone();
    c.sid = sid.into();
    c.media = MEDIA_WATER;
    c.weapon = None;
    c.weapons.clear();
    c.kmask = 0;
    c.speed = ratio(1125, 1000);
    c.move_turn_step = ratio(2225, 1000);
    c.move_step_interval_ms = 25;
    c.turn_step = ratio(4450, 1000);
    c.price = [0; NUM_RESOURCES];
    c.nohungry = true;
    c
}

/// Паром — `unit.script:2036-2048` и `objcustom.cfg:26618-26639`:
/// `transport = 80+40 = 120` (`:2043`), `usage = transport = 29` (`:2045`),
/// `explradius = 95` px (`:2047`), `exitMaxDelay = 0.375` с (`:2048`) → 8
/// тиков; точки выхода `(0, 0)` и `(5.5, 0)`; корпус `x ±1`, `z ±3.5`.
fn ferry() -> UnitClass {
    let mut c = hull("ferry");
    c.maxhp = 3000;
    c.radius = px(70);
    c.usage = 29;
    c.transport = 120;
    c.exit_delay_ticks = 8;
    c.explradius = px(95);
    c.exit_points = vec![V2::ZERO, V2::new(ratio(11, 2), Fx::ZERO)];
    // objcustom.cfg:26621-26626 — X ±1, Y −0.2…1, Z ±3.5.
    c.custom_aabb = Some([
        -Fx::ONE,
        Fx::ONE,
        -ratio(1, 5),
        Fx::ONE,
        -ratio(7, 2),
        ratio(7, 2),
    ]);
    c
}

/// Фрегат для обломков: `usage = frigate = 25`, `explradius = 80` px
/// (`unit.script:1982`).
fn frigate() -> UnitClass {
    let mut c = hull("frigate");
    c.maxhp = 12_000;
    c.radius = px(90);
    c.usage = 25;
    c.explradius = px(80);
    c
}

/// Рыболов: `usage = gc_obj_usage_fisher = 16` (dmscript.global:323) —
/// обломков не даёт (`unit.script:11427`).
fn fishboat() -> UnitClass {
    let mut c = hull("fishboat");
    c.usage = sim::naval::USAGE_FISHER;
    c.explradius = px(25);
    c
}

fn classes() -> Vec<UnitClass> {
    let mut v = m1_classes();
    assert_eq!(v.len(), CLASS_FERRY as usize);
    v.push(ferry());
    v.push(frigate());
    v.push(fishboat());
    v
}

/// Карта 64×64: суша, а ниже `top` (в ТАЙЛАХ) — вода в обоих слоях.
fn sea_map(top: i32) -> Map {
    let mut map = Map::open(64, 64);
    for hz in top * 2..128 {
        for hx in 0..128 {
            map.set_tag_both(hx, hz, TAG_WATER);
        }
    }
    map
}

fn world() -> World {
    let mut w = World::new(7, sea_map(20), classes());
    w.set_resources(0, [10_000; NUM_RESOURCES]);
    w
}

fn run(w: &mut World, ticks: u32) {
    for _ in 0..ticks {
        w.step(&[]);
    }
}

// N-K128. Запись берётся из дерева наций (country.script:3932-3939).
const FERRY_PRICE: [i64; NUM_RESOURCES] = [1000, 0, 0, 1250, 0, 0];

fn research_world() -> (World, UnitId, UnitId, u16) {
    let mut w = world();
    w.upgrade_defs = sim::classgen::build_upgrades(&[], &w.classes);
    let a = w.spawn(0, CLASS_FERRY, Map::tile_center(16, 32));
    let b = w.spawn(0, CLASS_FERRY, Map::tile_center(48, 32));
    let def = upgrade::def_index(&w.upgrade_defs, 0, "ferry.1").unwrap();
    (w, a, b, def)
}

fn enable_research(w: &mut World) {
    let century = upgrade::def_index(&w.upgrade_defs, 0, "auscen.1").unwrap();
    upgrade::apply(w, None, 0, century);
}

#[test]
fn ferry_research_uses_national_tree_and_checks_access_class_and_price() {
    let (mut w, a, _, def) = research_world();
    for nation in data::nation::all() {
        let ferry = upgrade::def_index(&w.upgrade_defs, nation.cid, "ferry.1");
        // country.script:3435,3932-3939
        if matches!(nation.sid.as_str(), "ukr" | "tur" | "alg" | "sco" | "mis") {
            assert!(ferry.is_none());
            continue;
        }
        let index = ferry.unwrap();
        let d = &w.upgrade_defs[index as usize];
        assert_eq!(d.place, "ferry");
        assert!(d.individual && !d.enabled);
        assert_eq!(
            (d.level, d.itype, d.value),
            (2, upg_type::SINGLE_INSIDE, 200)
        );
        assert_eq!((d.time_frames, d.x, d.y), (500, 2, 1));
        assert_eq!(d.price, FERRY_PRICE);
        let century = format!("{}cen.1", nation.sid);
        let age = upgrade::def_index(&w.upgrade_defs, nation.cid, &century).unwrap();
        assert!(w.upgrade_defs[age as usize].links.contains(&index));
    }
    let start = Command::UpgradeUnit {
        units: vec![a],
        upgrade: def,
    };
    w.step(std::slice::from_ref(&start));
    assert!(w.unit(a).unwrap().upgrade().is_none());
    enable_research(&mut w);
    w.clear_upgrade(0, "auscen.1");
    w.step(std::slice::from_ref(&start));
    assert!(w.unit(a).unwrap().upgrade().is_none());
    enable_research(&mut w);
    for k in [0, 3] {
        let mut short = FERRY_PRICE;
        short[k] -= 1;
        w.set_resources(0, short);
        w.step(std::slice::from_ref(&start));
        assert_eq!(w.resources(0), short);
        assert!(w.unit(a).unwrap().upgrade().is_none());
    }
    w.set_resources(0, FERRY_PRICE);
    let frigate = w.spawn(0, CLASS_FRIGATE, Map::tile_center(16, 48));
    let foreign = upgrade::def_index(&w.upgrade_defs, 1, "ferry.1").unwrap();
    w.step(&[
        Command::UpgradeUnit {
            units: vec![frigate],
            upgrade: def,
        },
        Command::UpgradeUnit {
            units: vec![a],
            upgrade: foreign,
        },
    ]);
    assert_eq!(w.resources(0), FERRY_PRICE);
    w.step(&[start]);
    assert_eq!(w.resources(0), [0; NUM_RESOURCES]);
    assert_eq!(w.stat(0).res_on_upgrade, FERRY_PRICE);
    assert_eq!(w.unit(a).unwrap().upgrade().unwrap().ticks, 1);
}

#[test]
fn ferry_research_completes_on_step_313_and_survives_save_and_snapshot() {
    let (mut w, a, b, def) = research_world();
    enable_research(&mut w);
    let start = Command::UpgradeUnit {
        units: vec![a, b],
        upgrade: def,
    };
    w.step(std::slice::from_ref(&start));
    assert!(w.unit(a).unwrap().upgrade().is_none());
    run(&mut w, 311);
    assert_eq!(w.unit(b).unwrap().upgrade().unwrap().ticks, 312);
    assert_eq!(transport::capacity(&w, b), 120);
    let mut restored = sim::saveload::load(&sim::saveload::save(&w).unwrap()).unwrap();
    let mut joined = sim::snapshot::load(&sim::snapshot::save(&w).unwrap()).unwrap();
    for world in [&mut w, &mut restored, &mut joined] {
        world.step(&[]);
        assert_eq!(world.unit(b).unwrap().upgrade(), None);
        assert_eq!(world.unit(b).unwrap().upg_level, 1);
        assert_eq!(world.unit(b).unwrap().add_transport, 200);
        assert_eq!(transport::capacity(world, b), 320);
        assert_eq!(transport::capacity(world, a), 120);
        assert_eq!(world.upgrade_start_tick(0, def), None);
        assert!(!world.has_upgrade(0, "ferry.1"));
    }
    for other in [&restored, &joined] {
        assert_eq!(
            sim::snapshot::state_hash(&w),
            sim::snapshot::state_hash(other)
        );
    }
    w.step(&[Command::UpgradeUnit {
        units: vec![b],
        upgrade: def,
    }]);
    assert_eq!(w.stat(0).res_on_upgrade, FERRY_PRICE);
    assert_eq!(w.unit(b).unwrap().upgrade(), None);
    w.step(&[start]);
    assert_eq!(w.unit(a).unwrap().upgrade().unwrap().ticks, 1);
}

#[test]
fn parallel_ferry_orders_cancel_one_and_reset_common_start() {
    let (mut w, a, b, def) = research_world();
    enable_research(&mut w);
    let start = Command::UpgradeUnit {
        units: vec![a, b],
        upgrade: def,
    };
    w.step(std::slice::from_ref(&start));
    w.step(std::slice::from_ref(&start));
    assert_eq!(w.upgrade_start_tick(0, def), Some(1));
    w.step(&[start]);
    assert_eq!(w.upgrade_start_tick(0, def), Some(1));
    assert_eq!(w.unit(a).unwrap().upgrade().unwrap().ticks, 2);
    assert_eq!(w.unit(b).unwrap().upgrade().unwrap().ticks, 3);
    w.step(&[Command::CancelUnitUpgrade {
        units: vec![a, b],
        upgrade: def,
    }]);
    assert_eq!(w.unit(a).unwrap().upgrade(), None);
    assert_eq!(w.unit(b).unwrap().upgrade().unwrap().ticks, 4);
    assert_eq!(w.upgrade_start_tick(0, def), None);
    assert_eq!(w.stat(0).res_on_upgrade, FERRY_PRICE);
    // Возврат в setres сразу, в тратимую казну при WriteRes (res.script:43-45).
    assert_eq!(
        w.pending_resources(0),
        [9000, 10000, 10000, 8750, 10000, 10000]
    );
    run(&mut w, 309);
    assert_eq!(w.resources(0), w.pending_resources(0));
    assert_eq!(transport::capacity(&w, b), 320);
    assert_eq!(transport::capacity(&w, a), 120);
}

#[test]
fn stop_move_and_death_discard_research_without_refund() {
    let (mut w, a, _, def) = research_world();
    enable_research(&mut w);
    w.step(&[Command::UpgradeUnit {
        units: vec![a],
        upgrade: def,
    }]);
    let stop = Command::Stop { units: vec![a] };
    let movement = Command::Move {
        units: vec![a],
        goal: Map::tile_center(32, 40),
        attack: false,
        dir: V2::ZERO,
    };
    for cmd in [stop, movement] {
        let mut interrupted = w.clone();
        interrupted.step(&[cmd]);
        assert_eq!(interrupted.unit(a).unwrap().upgrade(), None);
        assert_eq!(interrupted.upgrade_start_tick(0, def), Some(0));
        assert_eq!(interrupted.resources(0), w.resources(0));
        assert_eq!(interrupted.stat(0).res_on_upgrade, FERRY_PRICE);
    }
    let resources = w.resources(0);
    w.kill(a);
    let replacement = w.spawn(0, CLASS_FERRY, Map::tile_center(16, 32));
    assert_eq!(replacement.index, a.index);
    assert_eq!(w.unit(replacement).unwrap().upgrade(), None);
    assert_eq!(transport::capacity(&w, replacement), 120);
    w.step(&[Command::CancelUnitUpgrade {
        units: vec![a],
        upgrade: def,
    }]);
    assert_eq!(w.resources(0), resources);
    assert_eq!(w.stat(0).res_on_upgrade, FERRY_PRICE);
    assert_eq!(w.upgrade_start_tick(0, def), Some(0));
}

#[test]
fn ferry_research_and_cancel_round_trip_in_replay_with_starting_century() {
    let mut r = sim::scenario::sandbox_with(classes(), vec![], 316, 7);
    r.map = sea_map(20);
    r.upgrades = sim::classgen::build_upgrades(&[], &r.classes);
    let def = upgrade::def_index(&r.upgrades, 0, "ferry.1").unwrap();
    let century = upgrade::def_index(&r.upgrades, 0, "auscen.1").unwrap();
    let mine = upgrade::def_index(&r.upgrades, 0, "eurgol.4").unwrap();
    let opened = r.world();
    assert!(upgrade::access(&opened, 0, def).is_ok());
    assert!(upgrade::access(&opened, 0, mine).is_ok());
    assert_eq!(opened.upgrade_done_tick(0, century), Some(0));
    let mut normal = r.clone();
    normal.start.as_mut().unwrap().century18 = sim::start::Century18::Default;
    assert!(!upgrade::access(&normal.world(), 0, def).is_ok());
    let f = UnitId {
        index: 0,
        generation: 0,
    };
    let start = Command::UpgradeUnit {
        units: vec![f],
        upgrade: def,
    };
    r.commands = vec![
        (
            0,
            Command::Spawn {
                owner: 0,
                class: CLASS_FERRY,
                pos: Map::tile_center(32, 30),
            },
        ),
        (1, start.clone()),
        (
            2,
            Command::CancelUnitUpgrade {
                units: vec![f],
                upgrade: def,
            },
        ),
        (3, start),
    ];
    let decoded = sim::Replay::decode(&r.encode().unwrap()).unwrap();
    let w = decoded.run_with(|_, _| {});
    assert_eq!(transport::capacity(&w, f), 320);
    assert_eq!(w.stat(0).res_on_upgrade, FERRY_PRICE);
    assert_eq!(sim::snapshot::state_hash(&w), r.final_hash());
}

/// Паром на воде, приказ высадки к берегу «носом на север». Точка приказа —
/// у самой кромки: слот одиночного юнита в группе отстоит от неё на шаг
/// строя (`_group_GetShiftByDir`, передняя кромка), корпус встаёт на
/// `y ≈ 23.6`, и конец аппарели (5.5 по курсу) ложится на сушу `y ≈ 18.1`.
fn landed_ferry() -> (World, UnitId, V2) {
    let mut w = world();
    let f = w.spawn(0, CLASS_FERRY, Map::tile_center(32, 30));
    let goal = V2::new(ratio(65, 2), Fx::from_num(21));
    let dir = V2::new(Fx::ZERO, -Fx::ONE);
    w.step(&[Command::Landing {
        units: vec![f],
        goal,
        dir,
    }]);
    (w, f, goal)
}

/// Догнать до опущенной аппарели; возвращает (тик швартовки, тик rally).
fn moor(w: &mut World, f: UnitId) -> (u32, u32) {
    let mut moored = None;
    for t in 1..=600u32 {
        w.step(&[]);
        let u = w.unit(f).expect("паром жив");
        if moored.is_none() && u.trap_timer > 0 {
            moored = Some(t);
        }
        if u.rally.is_some() {
            return (moored.expect("таймер раньше rally"), t);
        }
    }
    panic!("паром не пришвартовался за 600 тиков");
}

// ---- §6.3 аппарель --------------------------------------------------------

/// `_unit_CheckTransportOpenTrap` (unit.script:11798-11819): по приходе в
/// режиме `landing` через `gc_unit_opentraptime = 1.3` с (dmscript.global:195)
/// = 26 тиков ставится точка сбора — конец аппарели, повёрнутый на курс
/// (`_unit_GetAbsLastExitPoint`, `:4255-4270`; `(5.5, 0)`,
/// objcustom.cfg:26634-26638).
#[test]
fn landing_lowers_the_ramp_after_one_point_three_seconds() {
    let (mut w, f, goal) = landed_ferry();
    assert!(
        w.unit(f).unwrap().rally.is_none(),
        "до прихода аппарель поднята"
    );
    let (t_moor, t_rally) = moor(&mut w, f);
    assert_eq!(
        t_rally - t_moor,
        u32::from(OPEN_TRAP_TICKS),
        "SetRallyPoint отложен ровно на 1.3 с"
    );
    let u = w.unit(f).unwrap();
    let rally = u.rally.unwrap();
    let expect = transport::ramp_end(&w, f).unwrap();
    assert_eq!(rally, expect);
    // Нос на север: конец аппарели на 5.5 тайла к меньшим y от корпуса.
    assert!(
        (u.pos - goal).len() < Fx::from_num(3),
        "паром встал у точки приказа (со сдвигом слота строя)"
    );
    assert!(
        (rally.y - (u.pos.y - ratio(11, 2))).abs() < ratio(1, 10),
        "аппарель 5.5 тайла по курсу"
    );
    assert!(rally.y < Fx::from_num(20), "конец аппарели на суше");
    assert!(
        transport::test_exit_point(&w.map, rally),
        "`_misc_TestTransportExitPoint`: свободная суша"
    );
}

/// N-K104. Коридор восточного парома в X,Z (objcustom.cfg:26628–26638,
/// progress/progress.inc/nothing.inc:241–265). При сходе первый кадр
/// пассажира стоит в центре корпуса и смотрит от конца аппарели.
#[test]
fn eastbound_ferry_disembarks_at_the_hull_facing_west() {
    use sim::map::half_cell_center;
    let mut map = Map::open(64, 64);
    for z in 0..map.half_height() {
        for x in 0..64 {
            map.set_tag_both(x, z, TAG_WATER);
        }
    }
    let mut w = World::new(7, map, classes());
    let start = half_cell_center(63, 40);
    let east = V2::from_int(1, 0);
    let f = w.spawn(0, CLASS_FERRY, start);
    w.units[f.index as usize].facing = east;
    // Вход Command::Landing в ядре использует шаг свободной группы.
    let pitch = sim::formation::group_pitch_px(w.classes[CLASS_FERRY as usize].radius);
    w.step(&[Command::Landing {
        units: vec![f],
        goal: start + east.scale(sim::formation::px(pitch) / 2),
        dir: east,
    }]);
    moor(&mut w, f);
    let ramp = w.unit(f).unwrap().rally.unwrap();
    assert_eq!(ramp - start, east.scale(ratio(11, 2)));
    let id = w.spawn(0, CLASS_PIKEMAN, ramp);
    w.step(&[Command::Board {
        units: vec![id],
        target: f,
    }]);
    for _ in 0..300 {
        if w.unit(id).unwrap().aboard.is_some() {
            break;
        }
        w.step(&[]);
    }
    assert_eq!(w.unit(id).unwrap().aboard, Some(f));
    w.step(&[Command::UnloadAll { units: vec![f] }]);
    let passenger = w.unit(id).unwrap();
    assert_eq!(passenger.aboard, None);
    assert!(passenger.is_being_born());
    assert!(matches!(
        passenger.order,
        Order::LeaveTransport { index: 1, .. }
    ));
    assert_eq!(passenger.pos, start);
    assert_eq!(passenger.facing, V2::from_int(-1, 0));
}

/// Приказ движения ПОДНИМАЕТ аппарель: отмена отложенного `SetRallyPoint`
/// (miscext.script:325-326) и сброс rally (`:332-336`).
#[test]
fn move_order_lifts_the_ramp() {
    let (mut w, f, _) = landed_ferry();
    moor(&mut w, f);
    assert!(w.unit(f).unwrap().rally.is_some());
    w.step(&[Command::Move {
        units: vec![f],
        goal: Map::tile_center(40, 40),
        attack: false,
        dir: V2::ZERO,
    }]);
    let u = w.unit(f).unwrap();
    assert!(u.rally.is_none(), "rally сброшен приказом движения");
    assert_eq!(u.trap_timer, 0);
}

/// Точка сбора над водой — `SetRallyPoint` не ставится
/// (`setrallypoint.inc:12-18`, лог `Wrong place for rally point`), десант
/// заперт (спека §10).
#[test]
fn ramp_over_water_gives_no_rally() {
    let mut w = world();
    // Нос на юг — в открытое море: конец аппарели над водой.
    let f = w.spawn(0, CLASS_FERRY, Map::tile_center(32, 30));
    w.step(&[Command::Landing {
        units: vec![f],
        goal: Map::tile_center(32, 33),
        dir: V2::new(Fx::ZERO, Fx::ONE),
    }]);
    let mut fired = false;
    for _ in 0..600 {
        w.step(&[]);
        let u = w.unit(f).unwrap();
        if u.trap_timer > 0 {
            fired = true;
        }
    }
    assert!(fired, "швартовка была");
    let u = w.unit(f).unwrap();
    assert!(u.rally.is_none(), "над водой rally не ставится");
    assert_eq!(
        w.map
            .tag_at(transport::ramp_end(&w, f).unwrap(), Layer::Buildings),
        TAG_WATER
    );
}

// ---- §6.2 посадка ---------------------------------------------------------

/// Посадка идёт только при опущенной аппарели (`_unit_UnitsCanGoInside`,
/// unit.script:10078): до неё команда пуста.
#[test]
fn boarding_needs_the_ramp_down() {
    let (mut w, f, _) = landed_ferry();
    let p = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(32, 16));
    w.step(&[Command::Board {
        units: vec![p],
        target: f,
    }]);
    assert!(
        matches!(w.unit(p).unwrap().order, Order::Idle),
        "аппарель поднята — приказа нет"
    );
    moor(&mut w, f);
    w.step(&[Command::Board {
        units: vec![p],
        target: f,
    }]);
    let u = w.unit(p).unwrap();
    let Order::GoTransport {
        target,
        goal,
        index,
    } = u.order
    else {
        panic!("ожидался gototransport, а не {:?}", u.order);
    };
    assert_eq!(target, f);
    assert_eq!(
        goal,
        w.unit(f).unwrap().rally.unwrap(),
        "цель — конец аппарели"
    );
    assert_eq!(index, sim::mine::NO_CORRIDOR);
    assert_eq!(
        transport::reserved(&w, f),
        1,
        "insidereserved (unit.script:5576)"
    );
}

/// Юнит доходит до аппарели, проходит по ней до центра парома и прячется
/// (`_unit_DoHideInside`, unit.script:3087-3099): жив, не играбелен, в
/// списке `inside`; население не меняется.
#[test]
fn units_walk_up_the_ramp_and_hide_inside() {
    let (mut w, f, _) = landed_ferry();
    moor(&mut w, f);
    let a = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(32, 16));
    let b = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(33, 16));
    let c = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(31, 16));
    let pop = sim::population::used(&w, 0);
    w.step(&[Command::Board {
        units: vec![a, b, c],
        target: f,
    }]);
    let mut seen_corridor = false;
    for _ in 0..400 {
        w.step(&[]);
        for id in [a, b, c] {
            if let Order::GoTransport { index, .. } = w.unit(id).unwrap().order {
                if index != sim::mine::NO_CORRIDOR {
                    seen_corridor = true;
                    assert!(
                        !w.unit(id).unwrap().is_playable(),
                        "в коридоре юнит в essential_birth"
                    );
                }
            }
        }
        if w.unit(f).unwrap().passengers.len() == 3 {
            break;
        }
    }
    assert!(seen_corridor, "коридор входа по аппарели был");
    let fu = w.unit(f).unwrap();
    assert_eq!(fu.passengers.len(), 3);
    for id in [a, b, c] {
        let u = w.unit(id).unwrap();
        assert!(u.alive);
        assert_eq!(u.aboard, Some(f));
        assert!(!u.is_playable());
        assert!(
            matches!(u.order, Order::Idle),
            "приказы стёрты (`_unit_FullClearOrders`)"
        );
    }
    assert_eq!(
        sim::population::used(&w, 0),
        pop,
        "спрятанные считаются населением"
    );
    assert_eq!(transport::occupied(&w, f), 3);
    assert_eq!(
        transport::capacity(&w, f),
        120,
        "transport = 80+40 (unit.script:2043)"
    );
}

#[test]
fn passengers_detour_to_the_ramp_or_release_the_reservation() {
    for first in [2, 0] {
        let (mut w, ferry, _) = landed_ferry();
        moor(&mut w, ferry);
        let id = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(21, 17));
        for y in first..20 {
            w.map.set_blocked(29, y, true);
        }
        w.step(&[Command::Board {
            units: vec![id],
            target: ferry,
        }]);
        let mut min_y = Fx::from_num(20);
        let mut corridor = false;
        for _ in 0..2000 {
            let u = w.unit(id).unwrap();
            if matches!(u.order, Order::Idle) {
                break;
            }
            if u.is_being_born() {
                corridor = true;
            } else {
                min_y = min_y.min(u.pos.y);
                assert!(!w.map.blocked_at(u.pos));
            }
            w.step(&[]);
        }
        assert_eq!(transport::reserved(&w, ferry), 0);
        assert_eq!(corridor, first == 2);
        assert_eq!(w.unit(id).unwrap().aboard, (first == 2).then_some(ferry));
        if corridor {
            assert!(min_y < Fx::from_num(2));
        }
    }
}

/// Место ограничено: при `transport = 2` из трёх приказ получают двое
/// ближайших (`maxcount = Min(maxinside − inside, count)`, player.script:1322).
#[test]
fn capacity_limits_the_boarding_order() {
    let mut cls = classes();
    cls[CLASS_FERRY as usize].transport = 2;
    let mut w = World::new(7, sea_map(20), cls);
    let f = w.spawn(0, CLASS_FERRY, Map::tile_center(32, 30));
    w.step(&[Command::Landing {
        units: vec![f],
        goal: V2::new(ratio(65, 2), Fx::from_num(21)),
        dir: V2::new(Fx::ZERO, -Fx::ONE),
    }]);
    moor(&mut w, f);
    let near = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(32, 16));
    let far = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(32, 8));
    let mid = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(32, 12));
    w.step(&[Command::Board {
        units: vec![far, mid, near],
        target: f,
    }]);
    let going =
        |w: &World, id: UnitId| matches!(w.unit(id).unwrap().order, Order::GoTransport { .. });
    assert!(going(&w, near));
    assert!(going(&w, mid));
    assert!(!going(&w, far), "дальнему места не хватило");
    assert_eq!(transport::reserved(&w, f), 2);
}

/// N-K-board-full. В ядре бронь считается по записанным приказам.
/// В скрипте резерв увеличивается до поиска слота (unit.script:5574–5583,4330–4358).
#[test]
fn full_queue_without_gather_leaves_the_last_ferry_place_available() {
    let (mut w, ferry, _) = landed_ferry();
    w.classes[CLASS_FERRY as usize].transport = 2;
    moor(&mut w, ferry);
    let aboard = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(32, 17));
    w.step(&[Command::Board {
        units: vec![aboard],
        target: ferry,
    }]);
    run(&mut w, 299);
    assert_eq!(w.unit(aboard).unwrap().aboard, Some(ferry));
    assert_eq!(transport::occupied(&w, ferry), 1);

    let full = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(31, 16));
    let next = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(32, 17));
    // dmscript.global:113 — 12 слотов вместе с действующим приказом.
    for x in 1..=12 {
        w.step(&[Command::Enqueue {
            units: vec![full],
            order: sim::OrderRequest::Move {
                goal: Map::tile_center(x, 10),
                attack: false,
                dir: V2::ZERO,
            },
        }]);
    }
    let orders = |w: &World| {
        let unit = w.unit(full).unwrap();
        (0..sim::orders::len(unit))
            .map(|i| sim::orders::slot(unit, i))
            .collect::<Vec<_>>()
    };
    let before = orders(&w);
    assert_eq!(before.len(), 12);
    assert!(before
        .iter()
        .all(|order| matches!(order, Order::Move { .. })));

    let board = |id| Command::Enqueue {
        units: vec![id],
        order: sim::OrderRequest::Board { target: ferry },
    };
    // Следующая команда в том же тике видит свободное место сразу.
    let mut same_tick = w.clone();
    same_tick.step(&[board(full), board(next)]);
    assert_eq!(orders(&same_tick), before);
    assert!(matches!(
        same_tick.unit(next).unwrap().order,
        Order::GoTransport { target, .. } if target == ferry
    ));
    assert_eq!(transport::reserved(&same_tick, ferry), 1);

    w.step(&[board(full)]);
    assert_eq!(orders(&w), before);
    assert_eq!(transport::reserved(&w, ferry), 0);
    assert_eq!(transport::occupied(&w, ferry), 1);

    w.step(&[board(next)]);
    assert!(matches!(
        w.unit(next).unwrap().order,
        Order::GoTransport { target, .. } if target == ferry
    ));
    assert_eq!(transport::reserved(&w, ferry), 1);
    assert_eq!(transport::occupied(&w, ferry), 2);
    w.step(&[Command::Stop { units: vec![next] }]);
    assert_eq!(transport::reserved(&w, ferry), 0);
    assert_eq!(transport::occupied(&w, ferry), 1);

    w.step(&[board(next)]);
    assert_eq!(transport::reserved(&w, ferry), 1);
    run(&mut w, 300);
    assert_eq!(w.unit(next).unwrap().aboard, Some(ferry));
    assert_eq!(transport::reserved(&w, ferry), 0);
    assert_eq!(transport::occupied(&w, ferry), 2);
}

#[test]
fn upgraded_ferry_reserves_only_free_places_including_passengers() {
    let (mut w, f, _) = landed_ferry();
    moor(&mut w, f);
    w.upgrade_defs = sim::classgen::build_upgrades(&[], &w.classes);
    enable_research(&mut w);
    let def = upgrade::def_index(&w.upgrade_defs, 0, "ferry.1").unwrap();
    w.step(&[Command::UpgradeUnit {
        units: vec![f],
        upgrade: def,
    }]);
    run(&mut w, 312);
    assert_eq!(transport::capacity(&w, f), 320);
    let passenger = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(32, 17));
    w.step(&[Command::Board {
        units: vec![passenger],
        target: f,
    }]);
    run(&mut w, 300);
    assert_eq!(w.unit(passenger).unwrap().aboard, Some(f));
    let candidates: Vec<_> = (0..320)
        .map(|k| w.spawn(0, CLASS_PIKEMAN, Map::tile_center(1 + k % 60, 1 + k / 60)))
        .collect();
    w.step(&[Command::Board {
        units: candidates,
        target: f,
    }]);
    // unit.script:5567-5576, player.script:1257-1262
    assert_eq!(transport::reserved(&w, f), 319);
    assert_eq!(transport::occupied(&w, f), 320);
    let extra = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(32, 17));
    w.step(&[Command::Board {
        units: vec![extra],
        target: f,
    }]);
    assert_eq!(transport::occupied(&w, f), 320);
    assert_eq!(w.unit(extra).unwrap().order, Order::Idle);
}

#[test]
fn unloading_suspends_research_and_queued_research_can_be_cancelled() {
    let (mut w, f, _) = landed_ferry();
    moor(&mut w, f);
    for k in 0..2 {
        let passenger = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(32, 17 - k));
        w.step(&[Command::Board {
            units: vec![passenger],
            target: f,
        }]);
        run(&mut w, 300);
        assert_eq!(w.unit(passenger).unwrap().aboard, Some(f));
    }
    w.upgrade_defs = sim::classgen::build_upgrades(&[], &w.classes);
    enable_research(&mut w);
    let def = upgrade::def_index(&w.upgrade_defs, 0, "ferry.1").unwrap();
    w.step(&[Command::UpgradeUnit {
        units: vec![f],
        upgrade: def,
    }]);
    let order = w.unit(f).unwrap().upgrade().unwrap();
    w.step(&[Command::UnloadAll { units: vec![f] }]);
    assert_eq!(w.unit(f).unwrap().upgrade_slot(), Some(1));
    assert_eq!(w.unit(f).unwrap().upgrade(), Some(order));
    let mut cancelled = w.clone();
    cancelled.step(&[Command::CancelUnitUpgrade {
        units: vec![f],
        upgrade: def,
    }]);
    assert_eq!(cancelled.unit(f).unwrap().upgrade(), None);
    assert_eq!(cancelled.stat(0).res_on_upgrade, [0; NUM_RESOURCES]);
    assert_eq!(
        cancelled.unit(f).unwrap().order,
        Order::ExitUnits { amount: 1 }
    );
    run(&mut w, 8);
    assert_eq!(w.unit(f).unwrap().upgrade_slot(), Some(0));
    assert_eq!(w.unit(f).unwrap().upgrade(), Some(order));
    w.step(&[]);
    assert_eq!(w.unit(f).unwrap().upgrade().unwrap().ticks, order.ticks + 1);
}

/// Паром отчалил, пока юнит шёл по аппарели: приказ снимается, а тот, кто
/// стои́т над водой в `essential_birth`, тонет (miscext.script:414-428).
#[test]
fn unit_on_the_ramp_drowns_when_the_ferry_leaves() {
    let (mut w, f, _) = landed_ferry();
    moor(&mut w, f);
    let a = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(32, 17));
    let b = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(32, 4));
    w.step(&[Command::Board {
        units: vec![a, b],
        target: f,
    }]);
    // Ждём, пока `a` окажется в коридоре над водой; `b` ещё далеко на суше.
    let mut over_water = false;
    for _ in 0..200 {
        w.step(&[]);
        let u = w.unit(a).unwrap();
        if matches!(u.order, Order::GoTransport { index, .. } if index != sim::mine::NO_CORRIDOR)
            && w.map.tag_at(u.pos, Layer::Units) == TAG_WATER
        {
            over_water = true;
            break;
        }
    }
    assert!(over_water, "`a` должен был выйти на аппарель над водой");
    assert!(matches!(
        w.unit(b).unwrap().order,
        Order::GoTransport { .. }
    ));
    w.step(&[Command::Move {
        units: vec![f],
        goal: Map::tile_center(40, 40),
        attack: false,
        dir: V2::ZERO,
    }]);
    assert!(
        !w.units[a.index as usize].alive,
        "над водой — essential_death"
    );
    let bu = w.unit(b).unwrap();
    assert!(bu.alive, "на суше — essential_none");
    assert!(matches!(bu.order, Order::Idle), "приказ посадки снят");
}

// ---- §6.4 выгрузка --------------------------------------------------------

/// «Выгрузить всех» → `_unit_DoUnitsGoOutside` с хвоста списка
/// (unit.script:4543-4575): последний севший сходит первым, по одному за
/// `exitMaxDelay = 0.375` с = 8 тиков (`:2048`, `:12181`), коридором по
/// аппарели до её конца.
#[test]
fn unload_all_is_last_in_first_out_with_the_exit_delay() {
    let (mut w, f, _) = landed_ferry();
    moor(&mut w, f);
    let ids: Vec<UnitId> = (0..3)
        .map(|k| w.spawn(0, CLASS_PIKEMAN, Map::tile_center(32, 17 - k)))
        .collect();
    // Сажаем по одному, чтобы порядок списка был известен: a, b, c.
    for id in &ids {
        w.step(&[Command::Board {
            units: vec![*id],
            target: f,
        }]);
        for _ in 0..300 {
            w.step(&[]);
            if w.unit(*id).unwrap().aboard.is_some() {
                break;
            }
        }
        assert_eq!(w.unit(*id).unwrap().aboard, Some(f));
    }
    assert_eq!(w.unit(f).unwrap().passengers, ids);
    w.step(&[Command::UnloadAll { units: vec![f] }]);
    // Приказ `exitunits` с `amount = 3` первым; список перевёрнут.
    {
        let fu = w.unit(f).unwrap();
        assert_eq!(
            fu.passengers,
            vec![ids[1], ids[0]],
            "первый выпущен в тот же тик, остальные — в обратном порядке"
        );
        assert!(matches!(fu.order, Order::ExitUnits { amount: 2 }));
        assert_eq!(fu.exit_delay, 8, "exitMaxDelay = 0.375 с → 8 тиков");
    }
    let out = |w: &World, id: UnitId| w.unit(id).unwrap().aboard.is_none();
    assert!(out(&w, ids[2]) && !out(&w, ids[1]) && !out(&w, ids[0]));
    // Пока пассажир только показался, направление задают ep[0] − ep[1]
    // (progress/progress.inc/nothing.inc:253-258), а не шаг по аппарели.
    let passenger = w.unit(ids[2]).unwrap();
    let ship = w.unit(f).unwrap();
    assert!(matches!(
        passenger.order,
        Order::LeaveTransport { index: 1, .. }
    ));
    assert_eq!(passenger.pos, ship.pos);
    assert_eq!(passenger.facing, (ship.pos - ship.rally.unwrap()).norm());
    assert!(passenger.walking);
    run(&mut w, 7);
    assert!(!out(&w, ids[1]), "до истечения паузы второй не выходит");
    run(&mut w, 1);
    assert!(out(&w, ids[1]), "второй — через 8 тиков");
    assert!(!out(&w, ids[0]));
    run(&mut w, 8);
    assert!(out(&w, ids[0]), "третий — ещё через 8");
    assert!(
        matches!(w.unit(f).unwrap().order, Order::Idle),
        "пустой amount снимает приказ"
    );
    // Вышедший идёт по аппарели наружу и становится обычным на её конце.
    let rally = w.unit(f).unwrap().rally.unwrap();
    for _ in 0..200 {
        w.step(&[]);
        if ids.iter().all(|id| w.unit(*id).unwrap().is_playable()) {
            break;
        }
    }
    for id in &ids {
        let u = w.unit(*id).unwrap();
        assert!(u.is_playable(), "сошёл на берег");
        assert!(matches!(u.order, Order::Idle));
        assert!(
            (u.pos - rally).len() < ratio(1, 4),
            "стои́т у конца аппарели"
        );
    }
    assert!(
        w.unit(f).unwrap().rally.is_some(),
        "аппарель остаётся опущенной"
    );
}

/// Повторное нажатие при стоящем `exitunits` не меняет ничего:
/// `_unit_OrderExitUnit` ищет пассажира только в `inside[ordCount..]`
/// (`ordCount = orders[0].info.amount`, unit.script:4507, `:4511`), а все
/// уже назначены.
#[test]
fn unload_all_pressed_twice_changes_nothing() {
    let (mut w, f, _) = landed_ferry();
    moor(&mut w, f);
    let ids: Vec<UnitId> = (0..3)
        .map(|k| w.spawn(0, CLASS_PIKEMAN, Map::tile_center(31 + k, 17)))
        .collect();
    w.step(&[Command::Board {
        units: ids.clone(),
        target: f,
    }]);
    run(&mut w, 400);
    assert_eq!(w.unit(f).unwrap().passengers.len(), 3);
    w.step(&[Command::UnloadAll { units: vec![f] }]);
    let (list, order) = {
        let fu = w.unit(f).unwrap();
        (fu.passengers.clone(), fu.order)
    };
    assert!(matches!(order, Order::ExitUnits { amount: 2 }));
    w.step(&[Command::UnloadAll { units: vec![f] }]);
    let fu = w.unit(f).unwrap();
    assert_eq!(fu.passengers, list, "список не переставлен");
    assert_eq!(fu.order, order, "amount не вырос");
    assert!(fu.queue.is_empty(), "второго приказа нет");
}

/// Кнопка неактивна при поднятой аппарели (`showunitcontrol.inc:1528-1536`):
/// команда пуста.
#[test]
fn unload_all_needs_the_ramp_down() {
    let (mut w, f, _) = landed_ferry();
    moor(&mut w, f);
    let a = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(32, 17));
    w.step(&[Command::Board {
        units: vec![a],
        target: f,
    }]);
    run(&mut w, 300);
    assert_eq!(w.unit(a).unwrap().aboard, Some(f));
    w.step(&[Command::Move {
        units: vec![f],
        goal: Map::tile_center(36, 30),
        attack: false,
        dir: V2::ZERO,
    }]);
    w.step(&[Command::UnloadAll { units: vec![f] }]);
    let fu = w.unit(f).unwrap();
    assert!(!matches!(fu.order, Order::ExitUnits { .. }));
    assert_eq!(fu.passengers, vec![a], "десант остаётся на борту");
}

// ---- §8 п. 10: гибель гружёного парома -------------------------------------

/// Пассажиры тонут вместе с паромом, население ПАДАЕТ (кадр владельца
/// 2026-09-04, `docs/port/bricks/N-R19.md`).
#[test]
fn sunk_ferry_takes_its_passengers_down() {
    let (mut w, f, _) = landed_ferry();
    moor(&mut w, f);
    let ids: Vec<UnitId> = (0..3)
        .map(|k| w.spawn(0, CLASS_PIKEMAN, Map::tile_center(31 + k, 17)))
        .collect();
    w.step(&[Command::Board {
        units: ids.clone(),
        target: f,
    }]);
    run(&mut w, 400);
    assert_eq!(w.unit(f).unwrap().passengers.len(), 3);
    let pop = sim::population::used(&w, 0);
    w.set_hp(sim::world::Target::Unit(f), 0);
    w.step(&[]);
    assert!(w.unit(f).is_none(), "паром погиб");
    for id in &ids {
        assert!(w.unit(*id).is_none(), "пассажир погиб в том же тике");
    }
    assert_eq!(sim::population::used(&w, 0), pop - 4);
}

/// Обломки корабля — 25 снарядов `gDestructListShip` вокруг корпуса
/// (`cShipDestructCount = 25`, unit.script:11499; `debriswood` 300 урона в
/// 15 px, `PUEXPKORDEATH` 200 в 50 px, weapon.script:374, :382). Ковёр
/// вражеской пехоты в квадрате разброса (`0.5 − rnd·3.375` по каждой оси,
/// `:11506`) обязан пострадать; рыболов (`usage = fisher`) обломков не даёт
/// (`:11427`).
#[test]
fn sinking_ship_scatters_debris_but_a_fishboat_does_not() {
    let hurt_around = |class: u16| -> usize {
        let mut w = World::new(3, sea_map(0), classes());
        let at = Map::tile_center(32, 32);
        let ship = w.spawn(0, class, at);
        let mut carpet = Vec::new();
        let step = ratio(1, 4);
        for iy in -12..=2i64 {
            for ix in -12..=2i64 {
                let p = V2::new(at.x + step * ix, at.y + step * iy);
                carpet.push(w.spawn(1, CLASS_PIKEMAN, p));
            }
        }
        w.step(&[]);
        w.set_hp(sim::world::Target::Unit(ship), 0);
        w.step(&[]);
        assert!(w.unit(ship).is_none());
        carpet
            .iter()
            .filter(|id| w.units[id.index as usize].hp < m1_classes()[CLASS_PIKEMAN as usize].maxhp)
            .count()
    };
    assert!(hurt_around(CLASS_FRIGATE) > 0, "фрегат рвёт обломки");
    assert_eq!(hurt_around(CLASS_FISHBOAT), 0, "рыболов — нет");
}

/// Гружёный паром идёт с десантом: спрятанные не двигаются сами и не
/// участвуют в решётке, а после высадки в новом месте сходят на берег там.
#[test]
fn passengers_ride_along_and_land_elsewhere() {
    let (mut w, f, _) = landed_ferry();
    moor(&mut w, f);
    let a = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(32, 17));
    w.step(&[Command::Board {
        units: vec![a],
        target: f,
    }]);
    run(&mut w, 300);
    assert_eq!(w.unit(a).unwrap().aboard, Some(f));
    // Переход вдоль берега на 12 тайлов и новая высадка.
    w.step(&[Command::Landing {
        units: vec![f],
        goal: V2::new(ratio(89, 2), Fx::from_num(21)),
        dir: V2::new(Fx::ZERO, -Fx::ONE),
    }]);
    assert!(
        w.unit(f).unwrap().rally.is_none(),
        "в пути аппарель поднята"
    );
    moor(&mut w, f);
    let rally = w.unit(f).unwrap().rally.unwrap();
    assert!((rally.x - ratio(89, 2)).abs() < ratio(3, 4));
    w.step(&[Command::UnloadAll { units: vec![f] }]);
    run(&mut w, 200);
    let u = w.unit(a).unwrap();
    assert!(u.is_playable());
    assert!(
        (u.pos - rally).len() < ratio(1, 4),
        "сошёл у новой аппарели"
    );
}
