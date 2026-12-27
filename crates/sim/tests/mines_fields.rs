//! `sim.mines-fields`: шахты, залежи, поля и мельница.
//!
//! Планка сверки — **data**: каждое число со ссылкой `файл:строка` на
//! Steam-копию (пути от `data\`), допуск ноль. Спека —
//! `docs/spec/mines-fields.md`, разбор — `docs/design/m4-mines.md`.

use sim::building::{BuildingClass, Footprint};
use sim::class::{UnitClass, NUM_KINDS, NUM_RESOURCES};
use sim::economy::{RES_COAL, RES_FOOD, RES_GOLD, RES_IRON, RES_STONE, RES_WOOD};
use sim::field::{self, FieldState};
use sim::fx::{Fx, V2};
use sim::{mine, Command, Map, Order, World};

/// Крестьянин: `usage = gc_obj_usage_peasant = 23` (dmscript.global:330) —
/// только он умеет заходить в шахту (unit.script:10053).
fn peasant() -> UnitClass {
    UnitClass {
        sid: "peaaus".into(),
        maxhp: 100,
        speed: Fx::from_num(6) / 5,
        radius: Fx::from_num(3) / 16,
        protection: [0; NUM_KINDS],
        price: [0; NUM_RESOURCES],
        weapon: None,
        build_ticks: 0,
        cost_percent: sim::production::COST_PERCENT_BASE,
        fishing: Default::default(),
        mercenary: false,
        usage: 23,
        aiforce: 0,
        shield: 0,
        material: sim::class::MATERIAL_BODY,
        kmask: sim::class::mmask(sim::class::MATERIAL_BODY),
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
    }
}

/// Пикинёр — «не крестьянин» для проверки фильтра `_unit_CanGoInside`.
fn soldier() -> UnitClass {
    UnitClass {
        sid: "pikeman".into(),
        usage: 20,
        aiforce: 0,
        ..peasant()
    }
}

/// Шахта `eurgol` по unit.script:2311-2323: maxhp 2500, usage 7,
/// peasantabsorber 5, produce[gold] 13, exitMaxDelay 0.5 с = 10 тиков.
fn gold_mine() -> BuildingClass {
    let mut c = BuildingClass::simple("eurgol", 2500, Footprint::rect(2, 2));
    c.usage = sim::building::USAGE_MINE;
    c.peasant_absorber = 5;
    c.produce[RES_GOLD as usize] = 13;
    c.exit_delay_ticks = 10;
    c.clearance = 0;
    // `SetObjBuildingProperties(objprop, objbase, 2500, 300, 0)` —
    // buildtime 300 (unit.script:2313), цена 0/100/100/0/0/0 (:2314). Нужно
    // тестам, где шахту ДОСТРАИВАЮТ, а не ставят готовой.
    c.buildtime = 300;
    c.price = [0, 100, 100, 0, 0, 0];
    // Секция `ExitPoints` шахты `eurgol` (data/game/var/objcustom.cfg:
    // 10547-10558): ep[0] = (0.27, −0.25) — внутри контура, ep[1] =
    // (−1.69, 1.68) — снаружи. Первая точка есть КОРИДОР ВХОДА, вторая —
    // цель подхода (`_unit_GetAbsLastExitPoint`, miscext.script:371).
    // Футпринт здесь условный (1×1 тайл против 4×5 у оригинала), а точки
    // настоящие: коридор проверяется по числам игры.
    c.exit_points = vec![
        V2::new(Fx::from_num(27) / 100, Fx::from_num(-25) / 100),
        V2::new(Fx::from_num(-169) / 100, Fx::from_num(168) / 100),
    ];
    c.exit_point = c.exit_points[1];
    c.exit_point_prev = Some(c.exit_points[0]);
    c
}

/// Мельница `eurmil` (unit.script:2141-2151): usage = gc_obj_usage_mill = 1.
fn mill() -> BuildingClass {
    let mut c = BuildingClass::simple("eurmil", 20_000, Footprint::rect(2, 2));
    c.usage = field::USAGE_MILL;
    c.resource_base[RES_FOOD as usize] = true;
    c
}

fn world_with(classes: Vec<UnitClass>, buildings: Vec<BuildingClass>) -> World {
    World::new(1, Map::open(64, 64), classes).with_building_classes(buildings)
}

/// Поставить шахту и выдать `n` крестьянам приказ «внутрь». Крестьяне стоят
/// в тайле от входа: за один тик они не дойдут, и состояние «идёт внутрь»
/// наблюдаемо.
fn mine_ordered(n: u32) -> (World, sim::BuildingId) {
    let mut w = world_with(vec![peasant()], vec![gold_mine()]);
    let b = w
        .place_building(0, 0, Map::tile_center(10, 10))
        .expect("шахта поставлена");
    let start = Map::tile_center(10, 13);
    let units: Vec<_> = (0..n).map(|_| w.spawn(0, 0, start)).collect();
    w.step(&[Command::GoInside { units, target: b }]);
    (w, b)
}

/// То же плюс время дойти: крестьяне уже внутри.
fn mine_with_peasants(n: u32) -> (World, sim::BuildingId) {
    let (mut w, b) = mine_ordered(n);
    for _ in 0..120 {
        w.step(&[]);
    }
    assert_eq!(
        w.buildings[b.index as usize].inside.len(),
        n as usize,
        "крестьяне обязаны были дойти и зайти"
    );
    (w, b)
}

// ---- §9.4, §6.1: вместимость и состав шахты ----------------------------

#[test]
fn mine_capacity_is_five_and_extra_peasants_stay_outside() {
    let (w, b) = mine_ordered(8);
    let bi = b.index as usize;
    // peasantabsorber = 5 (unit.script:2315).
    assert_eq!(mine::capacity(&w, bi), 5);
    // Приказ выдан ровно пятерым: `maxcount = Min(maxinside-inside, |list|)`
    // (player.script:1322).
    assert_eq!(mine::reserved(&w, bi), 5);
    assert_eq!(w.buildings[bi].inside.len(), 0, "внутрь ещё не зашли");
    let going = w
        .units
        .iter()
        .filter(|u| matches!(u.order, Order::GoInside { .. }))
        .count();
    assert_eq!(going, 5);
}

#[test]
fn only_peasants_enter_the_mine() {
    let mut w = world_with(vec![peasant(), soldier()], vec![gold_mine()]);
    let b = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let entry = Map::tile_center(10, 12);
    let pea = w.spawn(0, 0, entry);
    let sol = w.spawn(0, 1, entry);
    // Отправителя проверяет HostSession::command_valid (включая смешанный
    // список). В World::step сторона отправителя уже отсутствует.
    w.step(&[Command::GoInside {
        units: vec![pea, sol],
        target: b,
    }]);
    assert!(matches!(w.unit(pea).unwrap().order, Order::GoInside { .. }));
    assert_eq!(w.unit(sol).unwrap().order, Order::Idle);
}

#[test]
fn peasants_hide_inside_and_are_not_playable() {
    let (w, b) = mine_with_peasants(5);
    // Спавн в тайле от входа: за 120 тиков крестьяне доходят и прячутся.
    // (крестьяне уже внутри)
    let bi = b.index as usize;
    assert_eq!(w.buildings[bi].inside.len(), 5);
    assert_eq!(mine::reserved(&w, bi), 0, "резерв погашен входом");
    for u in w.units.iter() {
        assert!(u.alive, "юнит внутри жив");
        assert!(!u.is_playable(), "и при этом снят с карты");
    }
    // Население считает и сидящих: counter.farmused растёт при рождении
    // (unit.script:3816-3819) и от visual_hide не зависит.
    assert_eq!(sim::population::used(&w, 0), 5);
}

// ---- §11.3-11.5: КОРИДОР ВХОДА -----------------------------------------

/// Цель приказа — ПОСЛЕДНЯЯ точка выхода, а не «край футпринта»:
/// `_unit_GetAbsLastExitPoint(trgHnd, true, x, y, z)` +
/// `_unit_SetSTP(hnd, x, z)` (`lib/miscext.script:371-374`).
#[test]
fn go_inside_aims_at_the_last_exit_point() {
    let (w, b) = mine_ordered(1);
    let base = w.buildings[b.index as usize].pos();
    let expect = base + V2::new(Fx::from_num(-169) / 100, Fx::from_num(168) / 100);
    match w.units[0].order {
        Order::GoInside { goal, index, .. } => {
            assert_eq!(goal, expect, "цель — ep[eCount-1] (objcustom.cfg:10553)");
            assert_eq!(index, mine::NO_CORRIDOR, "коридор ещё не начат");
        }
        other => panic!("ожидался GoInside, а не {other:?}"),
    }
}

#[test]
fn mine_approach_needs_a_path_before_the_corridor() {
    for last in [30, 63] {
        let mut w = world_with(vec![peasant()], vec![gold_mine()]);
        for y in 0..=last {
            w.map.set_blocked(12, y, true);
        }
        let b = w.place_building(0, 0, Map::tile_center(15, 10)).unwrap();
        let id = w.spawn(0, 0, Map::tile_center(4, 10));
        w.step(&[Command::GoInside {
            units: vec![id],
            target: b,
        }]);
        let mut max_y = Fx::ZERO;
        let mut corridor = false;
        for _ in 0..2000 {
            let u = w.unit(id).unwrap();
            if matches!(u.order, Order::Idle) {
                break;
            }
            if u.is_being_born() {
                corridor = true;
            } else {
                assert!(!w.map.blocked_at(u.pos));
                max_y = max_y.max(u.pos.y);
            }
            w.step(&[]);
        }
        let bi = b.index as usize;
        assert_eq!(mine::reserved(&w, bi), 0);
        assert_eq!(corridor, last == 30);
        assert_eq!(w.buildings[bi].inside.len(), usize::from(last == 30));
        if corridor {
            assert!(max_y >= Fx::from_num(31));
        }
    }
}

#[test]
fn a_fully_covered_entrance_does_not_hide_the_worker_from_afar() {
    let mut w = world_with(vec![peasant()], vec![gold_mine()]);
    let b = w.place_building(0, 0, Map::tile_center(15, 10)).unwrap();
    let id = w.spawn(0, 0, Map::tile_center(4, 10));
    for y in 8..=16 {
        for x in 10..=18 {
            w.map.set_blocked(x, y, true);
        }
    }
    w.step(&[Command::GoInside {
        units: vec![id],
        target: b,
    }]);
    let u = w.unit(id).unwrap();
    assert_eq!(u.order, Order::Idle);
    assert!(u.is_playable());
    assert_eq!(mine::reserved(&w, b.index as usize), 0);
}

/// Дойдя до последней точки выхода, крестьянин ВРЕЗАЕТ коридор
/// (`progress/progress.inc/nothing.inc:201-217`) и идёт по точкам выхода в
/// обратном порядке — сквозь контур шахты. Пока он в коридоре, тег
/// `essential_birth` (`miscext.script:406-407`): юнит не играбелен, но жив,
/// видим и всё ещё держит место (`insidereserved`).
#[test]
fn the_entry_corridor_walks_the_peasant_through_the_mine_contour() {
    let (mut w, b) = mine_ordered(1);
    let bi = b.index as usize;
    let base = w.buildings[bi].pos();
    let inner = base + V2::new(Fx::from_num(27) / 100, Fx::from_num(-25) / 100);

    // Ждём входа в коридор.
    let mut seen_corridor = false;
    let mut deepest = None;
    for _ in 0..200 {
        w.step(&[]);
        if let Order::GoInside { index, .. } = w.units[0].order {
            if index != mine::NO_CORRIDOR {
                seen_corridor = true;
                assert_eq!(index, 0, "у шахты ровно одна врезанная точка: eCount-1");
                assert!(!w.units[0].is_playable(), "в коридоре юнит не играбелен");
                assert!(w.units[0].is_being_born(), "и это тот же тег, что у выхода");
                assert_eq!(mine::reserved(&w, bi), 1, "место всё ещё зарезервировано");
                deepest = Some(w.units[0].pos);
            }
        }
        if w.units[0].inside.is_some() {
            break;
        }
    }
    assert!(seen_corridor, "коридор входа обязан был включиться");
    assert_eq!(w.buildings[bi].inside.len(), 1, "крестьянин внутри");
    // Прячется он в НУЛЕВОЙ точке выхода — внутри контура шахты, а не у
    // её края (`move_idle` на конце трека, miscext.script:380-385).
    assert_eq!(w.units[0].pos, inner, "спрятался в ep[0]");
    let last = deepest.expect("коридор был");
    assert!(
        (last - base).len() < (base - Map::tile_center(10, 13)).len(),
        "последний шаг коридора ближе к центру шахты, чем старт"
    );
}

/// Вход сравнивает каждую точку с целью приказа, даже когда предыдущий
/// шаг увёл юнита от неё (progress/progress.inc/nothing.inc:199-215).
#[test]
fn entry_skips_only_points_within_epsilon_of_the_goal() {
    let mut c = gold_mine();
    let goal = c.exit_point;
    let epsilon = Fx::ONE / 1000;
    let inner = c.exit_points[0];
    let beyond = goal + V2::new(epsilon * 2, Fx::ZERO);
    c.exit_points = vec![inner, goal, beyond, goal + V2::new(epsilon, Fx::ZERO), goal];
    c.exit_point_prev = Some(c.exit_points[3]);
    let mut w = world_with(vec![peasant()], vec![c]);
    let b = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let u = w.spawn(0, 0, Map::tile_center(10, 13));
    w.step(&[Command::GoInside {
        units: vec![u],
        target: b,
    }]);
    let mut visited = Vec::new();
    for _ in 0..200 {
        w.step(&[]);
        if let Order::GoInside { index, .. } = w.units[0].order {
            if index != mine::NO_CORRIDOR && visited.last() != Some(&index) {
                visited.push(index);
            }
        }
        if w.units[0].inside.is_some() {
            break;
        }
    }
    assert_eq!(visited, [2, 0]);
    assert_eq!(w.units[0].inside, Some(b));
    assert_eq!(w.units[0].pos, w.buildings[b.index as usize].pos() + inner);
}

/// Коридора нет у здания без секции `ExitPoints` (`eCount = 0`): цикл врезки
/// не даёт ни одной точки (`nothing.inc:201-217`), и юнит прячется прямо в
/// точке подхода.
#[test]
fn a_mine_without_exit_points_has_no_entry_corridor() {
    let mut c = gold_mine();
    c.exit_points = Vec::new();
    c.exit_point = V2::ZERO;
    c.exit_point_prev = None;
    let mut w = world_with(vec![peasant()], vec![c]);
    let b = w
        .place_building(0, 0, Map::tile_center(10, 10))
        .expect("шахта поставлена");
    let start = Map::tile_center(10, 13);
    let u = w.spawn(0, 0, start);
    w.step(&[Command::GoInside {
        units: vec![u],
        target: b,
    }]);
    for _ in 0..200 {
        w.step(&[]);
        if let Order::GoInside { index, .. } = w.units[0].order {
            assert_eq!(index, mine::NO_CORRIDOR, "врезать нечего");
        }
        if w.units[0].inside.is_some() {
            break;
        }
    }
    assert_eq!(w.buildings[b.index as usize].inside.len(), 1);
}

/// Хвост N-K102 п. 3. Шахта сменила владельца, пока крестьянин шёл: приказ
/// НЕ снимается — гейт живости смотрит только на играбельность цели
/// (`GetGameObjectPlayableObjectByHandle`, miscext.script:365). Крестьянин
/// доходит, его прячут внутрь БЕЗУСЛОВНО (`_unit_DoHideInside`, `:385`), и
/// только потом чужому заказывают выход
/// (`_unit_DoUnitsGoOutside(…, false, true)`, `:386-391` →
/// `_unit_OrderExitUnit(trg, go, bDoFirst)`, unit.script:4569) — то есть он
/// уходит ОБЫЧНОЙ очередью выпуска, а не мимо неё.
#[test]
fn a_mine_that_changed_hands_swallows_the_walker_and_orders_him_out() {
    let (mut w, b) = mine_ordered(1);
    let bi = b.index as usize;
    // Дать дойти до точки подхода, потом отдать шахту другому игроку.
    for _ in 0..60 {
        w.step(&[]);
    }
    w.buildings[bi].owner = 1;
    assert!(
        matches!(w.units[0].order, Order::GoInside { .. }),
        "приказ жив: владельца в гейте miscext.script:365 нет"
    );
    // Шахта только что кого-то выпустила — идёт пауза `exitMaxDelay`
    // (unit.script:2317). Она и делает наблюдаемым то, что в оригинале
    // происходит в один обработчик: гость УЖЕ внутри и УЖЕ заказан к выходу.
    w.buildings[bi].exit_delay = 40;
    let mut entered = false;
    for _ in 0..200 {
        w.step(&[]);
        if !w.buildings[bi].inside.is_empty() {
            entered = true;
            break;
        }
    }
    assert!(entered, "чужая шахта обязана была принять гостя");
    assert_eq!(w.buildings[bi].inside.len(), 1, "внутри он");
    assert_eq!(w.buildings[bi].exit_amount, 1, "и выход ему уже заказан");
    assert!(w.units[0].inside.is_some());
    // Пауза вышла — гость уходит обычным коридором ВЫХОДА.
    let mut left = false;
    for _ in 0..60 {
        w.step(&[]);
        if w.units[0].inside.is_none() {
            left = true;
            break;
        }
    }
    assert!(left, "выпуск обязан был состояться");
    assert!(w.units[0].is_being_born(), "и идёт он коридором выхода");
    assert!(w.buildings[bi].inside.is_empty());
    for _ in 0..200 {
        w.step(&[]);
    }
    assert!(w.units[0].alive, "гость жив");
    assert!(w.units[0].is_playable(), "и снова обычный юнит");
    assert_eq!(w.buildings[bi].inside.len(), 0, "внутри чужой шахты пусто");
    assert_eq!(mine::reserved(&w, bi), 0, "место не зависло");
}

/// N-K145. Прямой приказ ядра, без фильтров ПКМ и сетевого хоста.
#[test]
fn foreign_mine_takes_a_guest_without_a_corridor_and_gets_one_income_tick() {
    use sim::snapshot::{load, save, state_hash};
    let gold = RES_GOLD as usize;
    for teams in [[1, 1], [1, 2]] {
        let mut class = gold_mine();
        // Сделать один такт наблюдаемым в целой казне: 250 * 160 / 25000 = 1.
        class.produce[gold] = 250;
        let mut w = world_with(vec![peasant()], vec![class]);
        w.set_teams(&teams);
        let b = w.place_building(1, 0, Map::tile_center(10, 10)).unwrap();
        let p = w.spawn(0, 0, Map::tile_center(10, 13));
        w.step(&[Command::GoInside {
            units: vec![p],
            target: b,
        }]);
        assert!(matches!(
            w.units[0].order,
            Order::GoInside {
                entry_latched: Some(false),
                ..
            }
        ));
        assert_eq!(mine::reserved(&w, 0), 1);
        let mut copy = load(&save(&w).unwrap()).unwrap();
        if let Order::GoInside { entry_latched, .. } = &mut copy.units[0].order {
            *entry_latched = Some(true);
            assert_ne!(state_hash(&w), state_hash(&copy));
        }
        let mut copy = load(&save(&w).unwrap()).unwrap();
        for _ in 0..200 {
            w.step(&[]);
            copy.step(&[]);
            assert!(!w.units[0].is_being_born(), "чужая цель не даёт коридор");
            if w.units[0].inside.is_some() {
                break;
            }
        }
        assert_eq!(state_hash(&w), state_hash(&copy));
        assert_eq!(w.units[0].inside, Some(b));
        assert_eq!(w.buildings[0].exit_amount, 1);
        assert_eq!(mine::reserved(&w, 0), 0);
        assert_eq!(w.pending_resources(1)[gold], 1);
        assert_eq!(w.pending_resources(0)[gold], 0);
        w.step(&[]);
        assert!(w.units[0].inside.is_none());
        assert!(w.units[0].is_being_born());
        assert_eq!(w.buildings[0].exit_amount, 0);
        assert_eq!(w.pending_resources(1)[gold], 1);
    }
}

#[test]
fn queued_entry_latches_ownership_at_start_not_at_issue_or_arrival() {
    for (owner_at_start, expect_corridor) in [(0, true), (1, false)] {
        let mut w = world_with(vec![peasant()], vec![gold_mine()]);
        w.set_teams(&[1, 1]);
        let b = w
            .place_building(1 - owner_at_start, 0, Map::tile_center(10, 10))
            .unwrap();
        let p = w.spawn(0, 0, Map::tile_center(10, 20));
        w.step(&[
            Command::Move {
                units: vec![p],
                goal: Map::tile_center(15, 20),
                attack: false,
                dir: V2::ZERO,
            },
            Command::Enqueue {
                units: vec![p],
                order: sim::OrderRequest::GoInside { target: b },
            },
        ]);
        assert!(matches!(
            sim::orders::slot(&w.units[0], 1),
            Order::GoInside {
                entry_latched: None,
                ..
            }
        ));
        w.buildings[0].owner = owner_at_start;
        for _ in 0..300 {
            w.step(&[]);
            if matches!(
                w.units[0].order,
                Order::GoInside {
                    entry_latched: Some(_),
                    ..
                }
            ) {
                break;
            }
        }
        assert!(
            matches!(w.units[0].order, Order::GoInside { entry_latched: Some(own), .. } if own == expect_corridor)
        );
        w.buildings[0].owner = 1 - owner_at_start;
        let mut corridor = false;
        for _ in 0..600 {
            w.step(&[]);
            if w.units[0].inside.is_some() {
                break;
            }
            corridor |= w.units[0].is_being_born();
        }
        assert_eq!(w.units[0].inside, Some(b));
        assert_eq!(corridor, expect_corridor);
    }
}

/// Тот же захват, но ВРАГОМ: коридор входа не врезается вовсе — гейт врезки
/// требует, чтобы владелец цели не был мне врагом
/// (`gPlayer[my].enemyPlMask and gPlayer[trg].myplmask = 0`,
/// `progress/progress.inc/nothing.inc:185`; `myplmask = 1 shl id`,
/// player.script:116). Гость прячется прямо в точке подхода — и всё равно
/// сразу заказан к выходу.
#[test]
fn an_enemy_mine_swallows_the_walker_without_the_corridor() {
    let (mut w, b) = mine_ordered(1);
    let bi = b.index as usize;
    w.set_teams(&[1, 2]);
    assert!(w.player(0).is_enemy(1), "разные команды — враги");
    // Захват РАНЬШЕ, чем крестьянин дошёл до точки подхода: врезка коридора
    // ещё впереди, и гейт `nothing.inc:185` её отменяет.
    for _ in 0..20 {
        w.step(&[]);
    }
    assert!(!w.units[0].is_being_born(), "до цели ещё идти");
    w.buildings[bi].owner = 1;
    w.buildings[bi].exit_delay = 40;
    let mut entered = false;
    for _ in 0..200 {
        w.step(&[]);
        assert!(
            !w.units[0].is_being_born(),
            "врагу коридора не врезают (nothing.inc:185)"
        );
        if !w.buildings[bi].inside.is_empty() {
            entered = true;
            break;
        }
    }
    assert!(
        entered,
        "враг гостя всё равно принимает (miscext.script:385)"
    );
    assert_eq!(w.buildings[bi].exit_amount, 1, "и тут же выставляет");
}

/// Хвост N-K102 п. 1. Полуклетку ЦЕЛИ приказа (последняя точка выхода,
/// `_unit_SetSTP`, miscext.script:374) перекрыло соседнее здание. Оригиналу
/// это не мешает: путь считает движок, юнит встаёт в ближайшей достижимой
/// точке, оттуда приходит `move_idle` (`:380`) и вход продолжается. Наш
/// эквивалент — проекция цели на свободную полуклетку; без неё крестьянин
/// упирался бы в стену вечно, держа `insidereserved`.
#[test]
fn a_blocked_entry_point_does_not_freeze_the_walker() {
    // Сосед — здание 2×2 тайла: одной перекрытой полуклетки мало, крестьянин
    // дотягивается до цели с соседней (зазор входа 1/8 тайла больше, чем
    // расстояние от точки до края её полуклетки).
    let mut blocker = BuildingClass::simple("eurbar", 1000, Footprint::rect(4, 4));
    blocker.clearance = 0;
    let mut w = world_with(vec![peasant()], vec![gold_mine(), blocker]);
    let b = w
        .place_building(0, 0, Map::tile_center(10, 10))
        .expect("шахта поставлена");
    let bi = b.index as usize;
    // Цель подхода: ПОСЛЕДНЯЯ точка выхода (objcustom.cfg:10553-10557).
    let goal = w.buildings[bi].pos() + V2::new(Fx::from_num(-169) / 100, Fx::from_num(168) / 100);
    w.place_building_forced(0, 1, goal)
        .expect("сосед поставлен");
    assert!(w.map.blocked_at(goal), "точка подхода перекрыта");
    let free = w.map.nearest_free(goal, 16).expect("свободное рядом есть");
    assert!(
        (free - goal).len() > Fx::ONE / 8,
        "и подойти к ней на зазор входа неоткуда"
    );
    let u = w.spawn(0, 0, Map::tile_center(10, 13));
    w.step(&[Command::GoInside {
        units: vec![u],
        target: b,
    }]);
    assert_eq!(mine::reserved(&w, bi), 1, "место зарезервировано");
    for _ in 0..400 {
        w.step(&[]);
        if !w.buildings[bi].inside.is_empty() {
            break;
        }
    }
    assert_eq!(
        w.buildings[bi].inside.len(),
        1,
        "вошёл, хотя точка подхода занята"
    );
    assert_eq!(mine::reserved(&w, bi), 0, "и резерв не завис");
}

// ---- §6.2: достроил шахту — сам зашёл внутрь ---------------------------

/// `_unit_TryBuild` (unit.script:9416-9423): цель ДОСТРОЕНА, приказ не
/// `bRepair`, `usage = gc_obj_usage_mine` — строитель получает
/// `_unit_ClearOrders` + `_unit_OrderGoInside`. Приказ игрока не нужен.
#[test]
fn mine_builders_go_inside_by_themselves_and_income_starts() {
    let mut w = world_with(vec![peasant()], vec![gold_mine()]);
    let b = w
        .place_foundation(0, 0, Map::tile_center(10, 10))
        .expect("фундамент шахты");
    let units: Vec<_> = (0..3)
        .map(|k| w.spawn(0, 0, Map::tile_center(9 + k, 13)))
        .collect();
    w.step(&[Command::Build {
        units: units.clone(),
        target: b,
    }]);
    let bi = b.index as usize;
    // buildtime 300 при maxhp 2500 — deltahp 10, то есть 249 ударов на троих
    // плюс дорога туда и ко входу. Предел взят с запасом.
    let mut ticks = 0;
    while w.buildings[bi].inside.len() < 3 {
        w.step(&[]);
        ticks += 1;
        assert!(ticks < 6000, "строители так и не зашли в шахту");
    }
    assert!(w.building(b).unwrap().built, "шахта достроена");
    for id in &units {
        let u = w.unit(*id).expect("строитель жив");
        assert_eq!(u.inside, Some(b), "строитель внутри");
        assert_eq!(u.order, Order::Idle, "очередь пуста: _unit_ClearOrders");
        assert!(!u.is_playable(), "и снят с карты");
    }
    // Добыча пошла сама: resincome = produce*|inside| (unit.script:3028-3029).
    assert_eq!(mine::income(&w, 0)[RES_GOLD as usize], 39);
    let before = w.resources(0)[RES_GOLD as usize];
    for _ in 0..250 {
        w.step(&[]);
    }
    assert!(
        w.resources(0)[RES_GOLD as usize] > before,
        "золото капает без ручного приказа"
    );
}

/// РЕМОНТ внутрь не зовёт: ветка шахты стои́т под `not bRepair`
/// (unit.script:9416), у ремонта своя ветка без входа (:9443-9455).
#[test]
fn repairing_a_mine_does_not_send_the_peasant_inside() {
    let mut w = world_with(vec![peasant()], vec![gold_mine()]);
    let b = w
        .place_building(0, 0, Map::tile_center(10, 10))
        .expect("шахта поставлена");
    w.damage_building(b, 500);
    let p = w.spawn(0, 0, Map::tile_center(10, 13));
    w.step(&[Command::Repair {
        units: vec![p],
        target: b,
    }]);
    for _ in 0..600 {
        w.step(&[]);
    }
    assert_eq!(w.building(b).unwrap().hp, 2500, "починено");
    assert_eq!(w.unit(p).unwrap().inside, None, "ремонтник остался снаружи");
    assert!(w.buildings[b.index as usize].inside.is_empty());
}

/// Крестьянин ВНУТРИ шахты стои́т в НЕПРОХОДИМОЙ клетке под зданием — и
/// выталкиватель (`movement::unstick_pass`) обязан его НЕ трогать:
/// `visual_hide` снимает юнита с карты целиком (unit.script:3085-3099).
#[test]
fn a_peasant_inside_is_not_pushed_out_by_the_unstick_pass() {
    let mut w = world_with(vec![peasant()], vec![gold_mine()]);
    let b = w
        .place_building(0, 0, Map::tile_center(10, 10))
        .expect("шахта поставлена");
    let center = Map::tile_center(10, 10);
    let p = w.spawn(0, 0, center);
    w.units[p.index as usize].inside = Some(b);
    w.buildings[b.index as usize].inside.push(p);
    for _ in 0..40 {
        w.step(&[]);
    }
    assert_eq!(w.unit(p).unwrap().pos, center, "сидящего не сдвинули");
    assert_eq!(w.unit(p).unwrap().inside, Some(b), "и не выгнали наружу");
}

/// Состояние «внутри» целиком в снапшоте: и список здания, и обратная
/// ссылка юнита (CLAUDE.md п. 4).
#[test]
fn inside_survives_a_snapshot_round_trip() {
    let (mut w, b) = mine_with_peasants(3);
    let hash = sim::snapshot::state_hash(&w);
    let bytes = sim::snapshot::save(&w).expect("снапшот сохранён");
    let mut restored = sim::snapshot::load(&bytes).expect("снапшот загружен");
    assert_eq!(sim::snapshot::state_hash(&restored), hash);
    assert_eq!(restored.buildings[b.index as usize].inside.len(), 3);
    for u in restored.units.iter() {
        assert_eq!(u.inside, Some(b));
    }
    // Дальше два мира идут нога в ногу — включая выход наружу.
    let exit = Command::ExitUnits {
        buildings: vec![b],
        amount: 2,
    };
    w.step(std::slice::from_ref(&exit));
    restored.step(std::slice::from_ref(&exit));
    for _ in 0..60 {
        w.step(&[]);
        restored.step(&[]);
    }
    assert_eq!(w.buildings[b.index as usize].inside.len(), 1);
    assert_eq!(
        sim::snapshot::state_hash(&w),
        sim::snapshot::state_hash(&restored)
    );
}

// ---- §9.3, §6.3: доход шахты -------------------------------------------

/// Шахта с `n` крестьянами ВНУТРИ, без ходьбы: накопитель дохода на нуле, и
/// арифметику `_player_ProcessResourceIncome` видно с первого тика.
fn mine_loaded(n: u32) -> (World, sim::BuildingId) {
    let mut w = world_with(vec![peasant()], vec![gold_mine()]);
    let b = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let bi = b.index as usize;
    for _ in 0..n {
        let id = w.spawn(0, 0, Map::tile_center(10, 13));
        w.units[id.index as usize].inside = Some(b);
        w.buildings[bi].inside.push(id);
    }
    (w, b)
}

#[test]
fn income_rate_is_produce_times_32_over_250() {
    let (mut w, _) = mine_loaded(1);
    // resincome[gold] = produce * |inside| = 13 (unit.script:3028-3029).
    assert_eq!(mine::income(&w, 0)[RES_GOLD as usize], 13);

    // Спека §13.2: за 250 тиков (12.5 с) ровно floor(13*32*12.5/250) = 20.
    for _ in 0..250 {
        w.step(&[]);
    }
    // Доход шахты — приход, значит ложится в НАКОПИТЕЛЬ `setres`
    // (`res.script:43`); тратимая казна догоняет его через тик
    // (`writeres.inc:87-91`, `sim::treasury`), поэтому накопленное
    // за N тиков спрашиваем у накопителя.
    assert_eq!(w.pending_resources(0)[RES_GOLD as usize], 20);
    // Ещё 250 тиков — 41, а не 40: остаток не теряется.
    for _ in 0..250 {
        w.step(&[]);
    }
    assert_eq!(w.pending_resources(0)[RES_GOLD as usize], 41);
    // За 10 000 тиков (500 с) накопленное отличается от 13*32*500/250 = 832
    // не больше чем на 1 (спека §13.2).
    for _ in 0..9500 {
        w.step(&[]);
    }
    assert_eq!(w.pending_resources(0)[RES_GOLD as usize], 832);
}

#[test]
fn full_mine_gives_five_times_the_rate() {
    let (mut w, _) = mine_loaded(5);
    assert_eq!(mine::income(&w, 0)[RES_GOLD as usize], 5 * 13);
    // 5 крестьян = 8.32 золота/с ⇒ за 1000 тиков (50 с) = 416.
    for _ in 0..1000 {
        w.step(&[]);
    }
    // Доход шахты — приход, значит ложится в НАКОПИТЕЛЬ `setres`
    // (`res.script:43`); тратимая казна догоняет его через тик
    // (`writeres.inc:87-91`, `sim::treasury`), поэтому накопленное
    // за N тиков спрашиваем у накопителя.
    assert_eq!(w.pending_resources(0)[RES_GOLD as usize], 416);
}

/// Лестница апгрейдов вместимости: 5 → 10 → 18 → 28 → 40 → 55 → 95
/// (country.script:3871-3881), полная шахта 95-го уровня даёт
/// 95·13·32/250 = 158.08 золота/с (спека §6.4).
#[test]
fn capacity_ladder_and_income_of_a_maxed_mine() {
    let (mut w, b) = mine_loaded(0);
    let bi = b.index as usize;
    let mut cap = 0;
    for (add, expect) in [(5, 10), (8, 18), (10, 28), (12, 40), (15, 55), (40, 95)] {
        cap += add;
        w.buildings[bi].add_peasant_absorber = cap;
        assert_eq!(mine::capacity(&w, bi), expect);
    }
    for _ in 0..95 {
        let id = w.spawn(0, 0, Map::tile_center(10, 13));
        w.units[id.index as usize].inside = Some(b);
        w.buildings[bi].inside.push(id);
    }
    assert_eq!(mine::income(&w, 0)[RES_GOLD as usize], 95 * 13);
    // 158.08/с ⇒ за 100 тиков (5 с) ровно 790.
    for _ in 0..100 {
        w.step(&[]);
    }
    // Доход шахты — приход, значит ложится в НАКОПИТЕЛЬ `setres`
    // (`res.script:43`); тратимая казна догоняет его через тик
    // (`writeres.inc:87-91`, `sim::treasury`), поэтому накопленное
    // за N тиков спрашиваем у накопителя.
    assert_eq!(w.pending_resources(0)[RES_GOLD as usize], 790);
}

#[test]
fn income_only_counts_the_resource_the_mine_produces() {
    let (w, _) = mine_with_peasants(5);
    // (крестьяне уже внутри)
    let inc = mine::income(&w, 0);
    assert_eq!(inc[RES_GOLD as usize], 65);
    for k in [RES_FOOD, RES_WOOD, RES_STONE, RES_IRON, RES_COAL] {
        assert_eq!(inc[k as usize], 0, "ресурс {k} шахта не даёт");
    }
}

// ---- §6.5: выход, разрушение -------------------------------------------

#[test]
fn exit_order_releases_one_peasant_per_half_second() {
    let (mut w, b) = mine_with_peasants(5);
    // (крестьяне уже внутри)
    let bi = b.index as usize;
    w.step(&[Command::ExitUnits {
        buildings: vec![b],
        amount: 5,
    }]);
    // Первый вышел сразу, дальше — раз в exitMaxDelay = 0.5 с = 10 тиков.
    assert_eq!(w.buildings[bi].inside.len(), 4);
    for _ in 0..9 {
        w.step(&[]);
        assert_eq!(w.buildings[bi].inside.len(), 4, "пауза ещё не вышла");
    }
    w.step(&[]);
    assert_eq!(w.buildings[bi].inside.len(), 3);
    // Доход упал ровно на долю вышедших.
    assert_eq!(mine::income(&w, 0)[RES_GOLD as usize], 3 * 13);
    // Вышедшие снова на карте — но ещё в КОРИДОРЕ выхода: `_unit_GoOutside`
    // ставит `essential_birth` (unit.script:4477), и играбельность вернётся
    // только за последней точкой выхода (miscext.script:466-471).
    let out: Vec<_> = w
        .units
        .iter()
        .filter(|u| u.alive && u.inside.is_none())
        .collect();
    assert_eq!(out.len(), 2, "двое покинули список inside");
    assert!(
        out.iter().all(|u| u.is_being_born()),
        "оба идут коридором выхода"
    );
}

/// Кирпич N-K100. Выпущенный из шахты крестьянин выходит ТЕМ ЖЕ коридором,
/// что и новорождённый: `_unit_GoOutside` (unit.script:4460-4495) зовёт
/// `_unit_OrderLeave` (`:4476`) и ставит `essential_birth` (`:4477`), а
/// невидимому юниту приход пути телепортирует в `ep[0]` внутрь контура и
/// врезает точки выхода в голову трека
/// (progress/progress.inc/nothing.inc:219-266).
#[test]
fn the_released_peasant_walks_the_exit_corridor_from_the_zero_point() {
    let (mut w, b) = mine_with_peasants(1);
    let bi = b.index as usize;
    let base = w.buildings[bi].pos();
    let inner = base + V2::new(Fx::from_num(27) / 100, Fx::from_num(-25) / 100);
    let outer = base + V2::new(Fx::from_num(-169) / 100, Fx::from_num(168) / 100);

    w.step(&[Command::ExitUnits {
        buildings: vec![b],
        amount: 1,
    }]);
    // Тик выпуска: юнит вышел из списка, стои́т в ПОСЛЕДНЕЙ точке выхода
    // (unit.script:4443) и ещё невидим — путь не пришёл.
    assert!(w.buildings[bi].inside.is_empty());
    assert_eq!(w.units[0].pos, outer, "позиция из `_unit_OrderLeave`");
    assert!(w.units[0].is_hidden_at_birth(), "путь ещё не посчитан");
    assert!(!w.units[0].is_playable(), "в коридоре юнит не играбелен");

    // Следующий тик: телепорт в НУЛЕВУЮ точку — внутрь контура шахты.
    w.step(&[]);
    assert_eq!(w.units[0].pos, inner, "стартовал из ep[0]");
    assert!(!w.units[0].is_hidden_at_birth(), "и уже показан");
    assert!(w.units[0].is_being_born(), "но всё ещё в коридоре");

    // Дальше он идёт СКВОЗЬ контур к последней точке и там становится
    // обычным юнитом.
    let mut left = false;
    for _ in 0..200 {
        w.step(&[]);
        if w.units[0].is_playable() {
            left = true;
            break;
        }
        assert!(
            (w.units[0].pos - outer).len() <= (inner - outer).len(),
            "коридор ведёт от ep[0] к ep[1], а не мимо"
        );
    }
    assert!(left, "коридор обязан был закончиться");
    // Коридор кончается РОВНО в последней точке (`crate::birth` ставит юнита
    // на неё), но в том же тике фаза движения уже уводит его к точке сбора —
    // отсюда допуск в один шаг.
    assert!(
        (w.units[0].pos - outer).len() < Fx::ONE / 8,
        "вышел в последнюю точку выхода, а не мимо: {:?}",
        w.units[0].pos
    );
    assert!(w.units[0].inside.is_none());
}

/// Фронт выпущенного — тот же угол `_unit_OrderLeave` (unit.script:4445-4451),
/// что и у новорождённого: вектор от ПРЕДПОСЛЕДНЕЙ точки выхода к последней,
/// и только при непоставленной точке сбора (`not bRally`, `:4446`).
#[test]
fn the_released_peasant_faces_out_of_the_door() {
    let (mut w, b) = mine_with_peasants(1);
    let c = &w.building_classes[0];
    let out = (c.exit_point - c.exit_point_prev.expect("две точки")).norm();
    w.step(&[Command::ExitUnits {
        buildings: vec![b],
        amount: 1,
    }]);
    assert_eq!(w.units[0].facing, out, "«из двери наружу»");
}

#[test]
fn destroying_the_mine_kills_everyone_inside() {
    let (mut w, b) = mine_with_peasants(5);
    // (крестьяне уже внутри)
    assert_eq!(w.alive_by_owner(0), 5);
    w.demolish_building(b);
    // miscext2.script:4232-4243 → `_unit_DoUnitsGoOutside(bDead = True)`.
    assert_eq!(w.alive_by_owner(0), 0);
    assert_eq!(mine::income(&w, 0)[RES_GOLD as usize], 0);
}

#[test]
fn overflow_evicts_one_peasant_per_tick() {
    let (mut w, b) = mine_with_peasants(5);
    // (крестьяне уже внутри)
    let bi = b.index as usize;
    // Вместимость упала (в оригинале — откат апгрейда или смена владельца).
    w.buildings[bi].add_peasant_absorber = 0;
    let c = &mut w.building_classes[0];
    c.peasant_absorber = 2;
    for expect in [4usize, 3, 2] {
        w.step(&[]);
        assert_eq!(w.buildings[bi].inside.len(), expect);
    }
    w.step(&[]);
    assert_eq!(w.buildings[bi].inside.len(), 2, "лишних больше нет");
}

// ---- §9.13: числа шахты доезжают до продукта ----------------------------

/// Планка `data` берётся ПРОДУКТОМ: числа шахты обязаны доехать из
/// `unit.script` в класс здания через экстрактор и `classgen`.
#[test]
fn mine_class_from_extracted_data_matches_the_script() {
    let path = std::path::Path::new("../../extracted/buildings.ron");
    let Ok(db) = sim::classgen::BuildingDb::load(path) else {
        eprintln!("ПРОПУСК: нет extracted/buildings.ron (нужна Steam-копия)");
        return;
    };
    let classes = sim::classgen::build_buildings(&db);
    for sid in ["eurgol", "euriro", "eurcoa"] {
        let i = sim::classgen::building_index(&classes, sid).expect("класс шахты");
        let c = &classes[i as usize];
        assert_eq!(c.maxhp, 2500, "{sid}: unit.script:2313");
        assert_eq!(c.price, [0, 100, 100, 0, 0, 0], "{sid}: unit.script:2314");
        assert_eq!(
            c.usage,
            sim::building::USAGE_MINE,
            "{sid}: unit.script:2312"
        );
        assert_eq!(c.peasant_absorber, 5, "{sid}: unit.script:2315");
        assert_eq!(c.exit_delay_ticks, 10, "{sid}: 0.5 с, unit.script:2317");
        // buildtime 300 ⇒ 300*10/32 с = 93.75 с = 1875 тиков (misc.script:478).
        assert_eq!(c.build_ticks, 1875, "{sid}: unit.script:2313");
        let res = match sid {
            "eurgol" => RES_GOLD,
            "euriro" => RES_IRON,
            _ => RES_COAL,
        };
        assert_eq!(c.produce[res as usize], 13, "{sid}: unit.script:2319-2321");
        // Шахта строится вплотную к залежи: colRad = 0 (onmousedown.inc:240).
        assert_eq!(c.clearance, 0);
    }
    // Мельница — не шахта, но проверяем её usage: от него зависит посев.
    let mi = sim::classgen::building_index(&classes, "eurmil").expect("мельница");
    assert_eq!(classes[mi as usize].usage, field::USAGE_MILL);
    assert_eq!(classes[mi as usize].peasant_absorber, 0);
}

/// Хвост N-K102 п. 2. Точки выхода — такое же число планки `data`, как hp и
/// цена: на них целиком стоят оба коридора (вход — miscext.script:371 и
/// `progress/progress.inc/nothing.inc:201-217`, выход — unit.script:4443 и
/// `nothing.inc:231-260`). Проверяем ПРОДУКТОМ: числа обязаны доехать из
/// `objcustom.cfg` через экстрактор и `classgen` в класс здания.
#[test]
fn mine_exit_points_from_extracted_data_match_objcustom() {
    let path = std::path::Path::new("../../extracted/buildings.ron");
    let Ok(db) = sim::classgen::BuildingDb::load(path) else {
        eprintln!("ПРОПУСК: нет extracted/buildings.ron (нужна Steam-копия)");
        return;
    };
    let classes = sim::classgen::build_buildings(&db);
    // Секции `ExitPoints` трёх шахт в data/game/var/objcustom.cfg: `eurgol`
    // :10547-10558 (x = 0.27 :10549, z = −0.25 :10551; x = −1.69 :10554,
    // z = 1.68 :10556), `euriro` :10696-10707 (0.22/−0.2, −1.71/1.75),
    // `eurcoa` :10179-10190 (0.09/−0.12, −1.62/1.63). Пары — в сотых мировой
    // единицы, `y` (высота) в плоскость ядра не едет.
    let want: [(&str, [(i64, i64); 2]); 3] = [
        ("eurgol", [(27, -25), (-169, 168)]),
        ("euriro", [(22, -20), (-171, 175)]),
        ("eurcoa", [(9, -12), (-162, 163)]),
    ];
    for (sid, pts) in want {
        let i = sim::classgen::building_index(&classes, sid).expect("класс шахты");
        let c = &classes[i as usize];
        let got: Vec<V2> = pts
            .iter()
            .map(|(x, z)| V2::new(Fx::from_num(*x) / 100, Fx::from_num(*z) / 100))
            .collect();
        assert_eq!(c.exit_points, got, "{sid}: секция ExitPoints целиком");
        // Производные, на которых стоит механика: цель подхода и точка
        // рождения — ПОСЛЕДНЯЯ точка (`_unit_GetAbsLastExitPoint`), нулевая
        // точка коридора — первая (`_unit_GetAbsExitPoint(…, 0, …)`).
        assert_eq!(c.exit_point, got[1], "{sid}: последняя точка");
        assert_eq!(c.exit_point_prev, Some(got[0]), "{sid}: предпоследняя");
        // Коридор существует ровно потому, что точек ДВЕ: цикл врезки даёт
        // `eCount-1` точку (`nothing.inc:201-217`).
        assert_eq!(c.exit_points.len(), 2, "{sid}: точек ровно две");
    }
    // Рукодельная шахта этого файла несёт РОВНО те же точки, что продукт:
    // значит оба коридора проверяются числами игры, а не выдумкой теста.
    let gi = sim::classgen::building_index(&classes, "eurgol").expect("класс шахты");
    assert_eq!(gold_mine().exit_points, classes[gi as usize].exit_points);
}

// ---- §5: поле пшеницы ---------------------------------------------------

#[test]
fn field_grows_87_5_seconds_then_holds_25000() {
    let mut w = world_with(vec![peasant()], Vec::new());
    let n = w.spawn_field(Map::tile_center(5, 5));
    // Незрелое поле: brised = False (initial.inc:99), запас 0.
    assert_eq!(w.node(n).unwrap().hits, 0);
    assert!(!w.node(n).unwrap().raised());
    // 87.5 с = 1750 тиков; порог строгий (nothing.inc:42).
    for _ in 0..1750 {
        w.step(&[]);
    }
    assert!(!w.node(n).unwrap().raised(), "на 1750-м тике ещё растёт");
    w.step(&[]);
    let node = w.node(n).unwrap();
    assert!(node.raised(), "созрело на 1751-м тике");
    assert_eq!(node.hits, field::FIELD_MAX_HP, "gc_FieldMaxHP = 25000");
}

#[test]
fn field_res_dec_follows_fieldlife() {
    let w = world_with(vec![peasant()], Vec::new());
    // fieldlife = 0 → resdec = 100 (onaclanimationreachedwork.inc:24),
    // то есть 25000/100 = 251 удар до смерти поля (спека §5.3).
    assert_eq!(w.player(0).field_res_dec(), 100);
    // Академия `.4` даёт +200, кузница `.1` +100 (country.script:3490, 3714).
    for (life, dec) in [(100, 50), (200, 33), (300, 25), (460, 17)] {
        let mut p = sim::PlayerState::default();
        p.field_life = life;
        assert_eq!(p.field_res_dec(), dec, "fieldlife = {life}");
    }
}

/// Кирпич N-K98, §3.6 и §9 п. 13: состояние `DoExtract`
/// (`env/env.inc/doextract.inc:9-10`) снимает у еды ровно 1 hp за удар — и
/// это МЁРТВЫЙ код: во всей `data` его никто не зовёт (есть только
/// объявление `env/env.aix:46` и сам файл), в корпусе `cossacks.exe` строки
/// `DoExtract` нет. Настоящий вычет делает обработчик кадра удара:
/// `resdec = Max(1, floor(100/(1+fieldlife/100)))`
/// (`units/unit.inc/onaclanimationreachedwork.inc:24-26`), при `fieldlife = 0`
/// это 100. Тест сторожит именно расхождение 100 против 1: если кто-то
/// «перенесёт» `DoExtract`, число упадёт в сто раз.
#[test]
fn a_field_hit_costs_resdec_not_the_one_hp_of_dead_doextract() {
    let mut w = world_with(vec![peasant()], Vec::new());
    let n = w.spawn_field(Map::tile_center(5, 5));
    for _ in 0..1751 {
        w.step(&[]);
    }
    assert!(w.node(n).unwrap().raised(), "поле созрело");
    let full = w.node(n).unwrap().hits;
    let p = w.spawn(0, 0, Map::tile_center(5, 5));
    w.step(&[Command::Gather {
        units: vec![p],
        node: n,
    }]);
    let period = i64::from(sim::economy::HIT_TICKS[RES_FOOD as usize]);
    for _ in 0..(3 * period) {
        w.step(&[]);
    }
    // Удар на старте + три по периоду (ср. `hit_tempo_matches_animation_period`).
    assert_eq!(
        full - w.node(n).unwrap().hits,
        4 * 100,
        "четыре удара по 100 = resdec при fieldlife = 0, а не по 1 из DoExtract"
    );
    assert_eq!(
        w.player(0).field_res_dec(),
        100,
        "onaclanimationreachedwork.inc:24 при fieldlife = 0"
    );
}

#[test]
fn field_survives_exactly_two_harvests() {
    let mut w = world_with(vec![peasant()], Vec::new());
    let n = w.spawn_field(Map::tile_center(5, 5));
    let grow = |w: &mut World| {
        for _ in 0..1751 {
            w.step(&[]);
        }
    };
    grow(&mut w);
    assert!(w.node(n).unwrap().raised());
    // Жатва «в лоб»: снимаем запас как удары крестьянина (resdec = 100).
    w.nodes[n.index as usize].hits = -1;
    w.step(&[]);
    let node = w.node(n).unwrap();
    assert_eq!(node.field.unwrap().state, FieldState::Resting);
    assert_eq!(node.field.unwrap().transform, 0, "первая жатва потрачена");
    assert_eq!(node.hits, 0);

    // ОТДЫХ ВХОДИТ В ОКНО РОСТА, а не добавляется к нему: `timetransormlast`
    // ставится только при смерти (ontagstates.inc:87), а ветка
    // `essential_birth` (nothing.inc:34) таймер не трогает. Поэтому от
    // смерти до нового созревания проходит 87.5 с = 1751 тик, из которых
    // первые 437.5 (порог строгий ⇒ 438 тиков) поле «отдыхает».
    for _ in 0..438 {
        w.step(&[]);
    }
    let f = w.node(n).unwrap().field.unwrap();
    assert_eq!(
        f.state,
        FieldState::Growing,
        "после отдыха поле снова растёт"
    );
    assert_eq!(f.timer, 438, "таймер не перезапускался");
    // На самом переходе стадия нулевая: оригинал ставит её ТЕГОМ рождения
    // (`essential_birth or visual_stage_0`, nothing.inc:34), а поднимает уже
    // расчётом следующего тика (nothing.inc:46-47).
    assert_eq!(f.stage, 0);
    w.step(&[]);
    assert_eq!(
        w.node(n).unwrap().field.unwrap().stage,
        1,
        "floor(21.875/87.5*4) = 1"
    );
    // Созревание — на 1751-м тике ОТ СМЕРТИ: 438 + 1 + 1311 = 1750, ещё рано.
    for _ in 0..1311 {
        w.step(&[]);
    }
    assert_eq!(w.node(n).unwrap().field.unwrap().timer, 1750);
    assert!(
        !w.node(n).unwrap().raised(),
        "на 1750-м тике от смерти рано"
    );
    w.step(&[]);
    assert!(
        w.node(n).unwrap().raised(),
        "вторая жатва созрела на 1751-м"
    );
    assert_eq!(w.node(n).unwrap().hits, sim::field::FIELD_MAX_HP);

    w.nodes[n.index as usize].hits = -1;
    w.step(&[]);
    assert!(w.node(n).is_none(), "после второй жатвы поле исчезает");
}

#[test]
fn ripe_field_regrows_but_never_above_max() {
    let mut w = world_with(vec![peasant()], Vec::new());
    let n = w.spawn_field(Map::tile_center(5, 5));
    for _ in 0..1751 {
        w.step(&[]);
    }
    // Стадия 0 (hp >= 13000) — единственная, где работает подрост.
    w.nodes[n.index as usize].hits = 20_000;
    w.nodes[n.index as usize].field.as_mut().unwrap().timer = 0;
    for _ in 0..625 {
        w.step(&[]);
    }
    assert_eq!(w.node(n).unwrap().hits, 20_000, "31.25 с ещё не прошло");
    w.step(&[]);
    let hp = w.node(n).unwrap().hits;
    assert!((20_000..=field::FIELD_MAX_HP).contains(&hp), "hp = {hp}");
    // Стадия 1 (hp < 13000) подрост не запускает (nothing.inc:82).
    w.nodes[n.index as usize].hits = 10_000;
    w.nodes[n.index as usize].field.as_mut().unwrap().timer = 0;
    for _ in 0..700 {
        w.step(&[]);
    }
    assert_eq!(w.node(n).unwrap().hits, 10_000);
}

#[test]
fn unripe_field_is_not_picked_by_auto_search() {
    let mut w = world_with(vec![peasant()], vec![mill()]);
    let store = w.place_building(0, 0, Map::tile_center(20, 20)).unwrap();
    assert!(w.building(store).is_some());
    let n = w.spawn_field(Map::tile_center(5, 5));
    let u = w.spawn(0, 0, Map::tile_center(5, 5));
    // Ручной приказ на незрелое поле проходит (unit.script:5533-5546), но
    // первый же тик снимает его: `brised = False` не проходит отбор
    // (unit.script:4148), причём и в ветке резерва — она вложена в ту же
    // проверку, — а поиск без результата даёт `targetnotvalid` тем же тиком
    // (miscext.script:302-303, unit.script:9886-9893).
    w.step(&[Command::Gather {
        units: vec![u],
        node: n,
    }]);
    assert_eq!(w.unit(u).unwrap().order, Order::Idle);
}

// ---- §5.1: посев ---------------------------------------------------------

#[test]
fn seeding_makes_49_cells_and_costs_5_gold_each() {
    let mut w = world_with(vec![peasant()], vec![mill()]);
    w.set_resources(0, [0, 0, 0, 1000, 0, 0]);
    let b = w.place_building(0, 0, Map::tile_center(30, 30)).unwrap();
    w.step(&[Command::SeedField { buildings: vec![b] }]);
    // Сетка — 7x7 = 49 клеток (unit.script:6475-6476), но четыре из них
    // накрыты самой мельницей: проверка `GetMapCollisionTag(...) > 0`
    // (unit.script:6516) видит маску постройки, а маска мельницы стоит ровно
    // в центре посева. Это поведение оригинала, а не наша потеря.
    assert_eq!(field::seed_cells(V2::from_int(30, 30)).len(), 49);
    let cells = w.nodes_alive();
    assert_eq!(cells, 45, "49 минус 4 клетки под маской мельницы");
    // Цена — 5 золота за клетку (unit.script:1692), платят только созданные.
    assert_eq!(w.resources(0)[RES_GOLD as usize], 1000 - 5 * cells as i64);
    // Все клетки — поля в фазе роста.
    assert!(w
        .nodes
        .iter()
        .filter(|n| n.alive)
        .all(|n| n.kind == RES_FOOD && n.field.is_some() && !n.raised()));
}

#[test]
fn seeding_stops_when_gold_runs_out() {
    let mut w = world_with(vec![peasant()], vec![mill()]);
    // 100 золота = ровно 20 клеток (спека §13.6).
    w.set_resources(0, [0, 0, 0, 100, 0, 0]);
    let b = w.place_building(0, 0, Map::tile_center(30, 30)).unwrap();
    w.step(&[Command::SeedField { buildings: vec![b] }]);
    assert_eq!(w.nodes_alive(), 20);
    assert_eq!(w.resources(0)[RES_GOLD as usize], 0);
}

#[test]
fn seed_grid_step_is_1_6981_rotated_45_degrees() {
    let cells = field::seed_cells(V2::from_int(30, 30));
    assert_eq!(cells.len(), 49);
    // Шаг соседних клеток строки = size = 1.6981 (unit.script:6477).
    let step = (cells[1] - cells[0]).len();
    let want = Fx::from_num(16981) / Fx::from_num(10_000);
    assert!((step - want).abs() <= Fx::from_bits(1 << 12), "шаг {step}");
    // Сетка повёрнута: смещение строки ортогонально смещению столбца.
    let a = cells[1] - cells[0];
    let b = cells[7] - cells[0];
    assert!((a.x * b.x + a.y * b.y).abs() <= Fx::from_bits(1 << 12));
    // и обе оси не параллельны осям карты — это и есть поворот на 45°.
    assert!(a.x.abs() > Fx::ZERO && a.y.abs() > Fx::ZERO);
}

#[test]
fn mill_seeds_once_when_finished() {
    let mut w = world_with(vec![peasant()], vec![mill()]);
    w.set_resources(0, [0, 0, 0, 1000, 0, 0]);
    let b = w.place_foundation(0, 0, Map::tile_center(30, 30)).unwrap();
    assert_eq!(w.nodes_alive(), 0, "фундамент не сеет");
    // Достраиваем «в лоб» — стройку проверяет соседняя задача.
    let maxhp = w.building_classes[0].maxhp;
    w.buildings[b.index as usize].hp = maxhp;
    w.step(&[]);
    let after_first = w.nodes_alive();
    assert!(after_first > 0, "достроенная мельница сеет сама");
    w.step(&[]);
    assert_eq!(w.nodes_alive(), after_first, "и делает это ровно один раз");
}

#[test]
fn seeding_skips_cells_next_to_trees_and_deposits() {
    let mut w = world_with(vec![peasant()], vec![mill()]);
    w.set_resources(0, [0, 0, 0, 10_000, 0, 0]);
    let b = w.place_building(0, 0, Map::tile_center(30, 30)).unwrap();
    // 45 = 49 минус клетки под маской самой мельницы (см. тест выше).
    let clean = field::seed_preview(&w, b.index as usize).len();
    assert_eq!(clean, 45);
    // Дерево запрещает клетки ближе rad/3 = 1.528 (unit.script:6537).
    let cell = field::seed_cells(w.buildings[b.index as usize].pos())[0];
    w.spawn_resource_node(RES_WOOD, cell, 100);
    let with_tree = field::seed_preview(&w, b.index as usize).len();
    assert!(with_tree < clean, "дерево обязано вычесть хотя бы клетку");
    // Залежь запрещает вчетверо шире: rad = 4.585 (unit.script:6538).
    let mut w2 = world_with(vec![peasant()], vec![mill()]);
    let b2 = w2.place_building(0, 0, Map::tile_center(30, 30)).unwrap();
    let cell2 = field::seed_cells(w2.buildings[b2.index as usize].pos())[0];
    w2.spawn_resource_node(RES_GOLD, cell2, 1);
    let with_deposit = field::seed_preview(&w2, b2.index as usize).len();
    assert!(
        with_deposit < with_tree,
        "залежь режет больше клеток, чем дерево: {with_deposit} против {with_tree}"
    );
}

// ---- §5.1: досев мельницей (`_ai_DoSeedWheat`, EAI:3688-3698) ------------

#[test]
fn auto_seed_timer_is_60_seconds_and_staggered_by_slot() {
    // Слот 0: `lastseedwheattime := 0*0.25 + gc_global_TimeSeedWheat = 60`
    // (player.script:141), порог строгий `gametime > lasttime`
    // (squad.script:760) — первый заход на 1201-м тике.
    assert!(!field::auto_seed_due(1200, 0));
    assert!(field::auto_seed_due(1201, 0));
    assert!(!field::auto_seed_due(1202, 0));
    // Период слота 0 — ровно `gc_global_TimeSeedWheat + 0*3 = 60` с.
    assert!(field::auto_seed_due(1201 + 1200, 0));
    // Слот 1: первый заход на 0.25 с позже (`id*0.25`), период на 3 с длиннее
    // (`gc_global_TimeSeedWheat + plInd*3`, EAI:3896).
    assert!(!field::auto_seed_due(1205, 1));
    assert!(field::auto_seed_due(1206, 1));
    assert!(!field::auto_seed_due(1206 + 1200, 1));
    assert!(field::auto_seed_due(1206 + 1260, 1));
}

/// Мельница с засеянным полем, у которой одну клетку дожали ПОДЧИСТУЮ (вторая
/// жатва уничтожает объект, env/env.inc/ontagstates.inc:96-104).
fn field_with_one_cell_reaped(gold: i64) -> (World, usize) {
    let mut w = world_with(vec![peasant()], vec![mill()]);
    w.set_resources(0, [0, 0, 0, 1000, 0, 0]);
    let b = w.place_building(0, 0, Map::tile_center(30, 30)).unwrap();
    w.step(&[Command::SeedField { buildings: vec![b] }]);
    let full = w.nodes_alive();
    let i = (0..w.nodes.len()).find(|&i| w.nodes[i].alive).unwrap();
    let f = w.nodes[i].field.as_mut().unwrap();
    f.state = FieldState::Ripe;
    f.transform = 0;
    w.nodes[i].hits = -1;
    w.step(&[]);
    assert_eq!(w.nodes_alive(), full - 1, "клетка исчезла");
    let mut res = w.resources(0);
    res[RES_GOLD as usize] = gold;
    w.set_resources(0, res);
    (w, full)
}

#[test]
fn the_mill_sows_the_reaped_cell_again_when_there_is_gold() {
    let (mut w, full) = field_with_one_cell_reaped(1000);
    // Досев — раз в 60 с = 1200 тиков; мир уже на втором тике.
    for _ in 0..1199 {
        w.step(&[]);
    }
    assert_eq!(w.nodes_alive(), full - 1, "до 60-й секунды мельница молчит");
    w.step(&[]);
    assert_eq!(
        w.nodes_alive(),
        full,
        "мельница засеяла освободившееся место"
    );
    // Цена та же, что и у кнопки посева: 5 золота за клетку
    // (unit.script:1692, оплата — :6565).
    assert_eq!(w.resources(0)[RES_GOLD as usize], 995);
    // Новая клетка растёт с нуля, как и при обычном посеве
    // (initial.inc:98-104).
    let fresh = (0..w.nodes.len())
        .filter(|&i| w.nodes[i].alive)
        .find(|&i| w.nodes[i].field.map(|f| f.timer) == Some(0))
        .expect("свежая клетка");
    assert_eq!(w.nodes[fresh].field.unwrap().state, FieldState::Growing);
    assert_eq!(w.nodes[fresh].hits, 0);
}

#[test]
fn without_gold_the_mill_sows_nothing() {
    // 4 золота — на клетку (5) не хватает (`_unit_CanApplyCostByID`,
    // unit.script:6552).
    let (mut w, full) = field_with_one_cell_reaped(4);
    for _ in 0..1300 {
        w.step(&[]);
    }
    assert_eq!(w.nodes_alive(), full - 1, "без золота поле не прорастает");
    assert_eq!(w.resources(0)[RES_GOLD as usize], 4, "и золото не тронуто");
    // Появилось золото — на следующем заходе клетка садится.
    w.set_resources(0, [0, 0, 0, 100, 0, 0]);
    for _ in 0..1200 {
        w.step(&[]);
    }
    assert_eq!(w.nodes_alive(), full, "с золотом — прорастает само");
}

/// Мир до тика `tick` без единой команды (счётчик растёт в конце шага,
/// world/mod.rs:510 — значит заход досева тика `t` виден при `w.tick == t+1`).
fn run_to_tick(w: &mut World, tick: u64) {
    while w.tick < tick {
        w.step(&[]);
    }
}

/// Дожинает подчистую `k` живых клеток поля: вторая жатва уничтожает объект
/// (env/env.inc/ontagstates.inc:96-104). Засуха съедает клетки пачками,
/// поэтому помечаем все и добиваем одним тиком.
fn reap_cells(w: &mut World, k: usize) {
    let victims: Vec<usize> = (0..w.nodes.len())
        .filter(|&i| w.nodes[i].alive && w.nodes[i].field.is_some())
        .take(k)
        .collect();
    assert_eq!(victims.len(), k, "живых клеток меньше, чем просили сжать");
    for i in victims {
        let f = w.nodes[i].field.as_mut().unwrap();
        f.state = FieldState::Ripe;
        f.transform = 0;
        w.nodes[i].hits = -1;
    }
    w.step(&[]);
}

/// Мельница с полем, засеянным в тике 1.
fn sown_field() -> (World, usize) {
    let mut w = world_with(vec![peasant()], vec![mill()]);
    w.set_resources(0, [0, 0, 0, 1000, 0, 0]);
    let b = w.place_building(0, 0, Map::tile_center(30, 30)).unwrap();
    w.step(&[Command::SeedField { buildings: vec![b] }]);
    let full = w.nodes_alive();
    // 45 = 49 минус 4 клетки под маской самой мельницы (unit.script:6516).
    assert_eq!(full, 45, "поле засеяно целиком");
    (w, full)
}

#[test]
fn a_field_eaten_during_a_drought_comes_back_whole_on_the_first_paid_pass() {
    let (mut w, full) = sown_field();
    // Засуха: в казне 4 золота — на клетку (5) не хватает ни разу
    // (`_unit_CanApplyCostByID`, unit.script:6552).
    w.set_resources(0, [0, 0, 0, 4, 0, 0]);

    // Поле жнут долго: клетки уходят пачками, между пачками проходят заходы
    // досева слота 0 — тики 1201, 2401, 3601 (EAI:3896, player.script:141).
    let mut dead = 0usize;
    for (at, k) in [(600u64, 6usize), (1500, 7), (2800, 8)] {
        run_to_tick(&mut w, at);
        reap_cells(&mut w, k);
        dead += k;
        assert_eq!(w.nodes_alive(), full - dead, "клетки сжаты подчистую");
    }
    assert_eq!(dead, 21, "засуха съела 21 клетку из {full}");
    run_to_tick(&mut w, 3602);
    // Три захода позади — и ни один не посеял ни клетки.
    assert_eq!(
        w.nodes_alive(),
        full - dead,
        "без золота досев не сажает ничего"
    );
    assert_eq!(w.resources(0)[RES_GOLD as usize], 4, "и казну не трогает");

    // Пошло золото — ровно на все умершие клетки.
    w.set_resources(0, [0, 0, 0, 5 * dead as i64, 0, 0]);
    run_to_tick(&mut w, 4802);
    // `_ai_DoSeedWheat` зовёт `_unit_DoSeedWheat` (EAI:3697), а тот за ОДИН
    // вызов обходит все 49 клеток (unit.script:6480-6570): долг засухи
    // закрывается целиком на ближайшем заходе, а не по клетке в минуту.
    assert_eq!(
        w.nodes_alive(),
        full,
        "заход восстановил всё поле разом: {dead} клеток"
    );
    assert_eq!(
        w.resources(0)[RES_GOLD as usize],
        0,
        "списано ровно 5 золота за клетку × {dead}"
    );
}

#[test]
fn a_half_empty_treasury_sows_only_the_cells_it_pays_for() {
    let (mut w, full) = sown_field();
    reap_cells(&mut w, 10);
    assert_eq!(w.nodes_alive(), full - 10);
    // 23 золота = четыре клетки по 5 и три золотых в остатке: гейт и оплата
    // идут на КАЖДУЮ клетку отдельно (unit.script:6552 и :6565).
    w.set_resources(0, [0, 0, 0, 23, 0, 0]);
    run_to_tick(&mut w, 1202);
    assert_eq!(w.nodes_alive(), full - 6, "посажено ровно четыре клетки");
    assert_eq!(
        w.resources(0)[RES_GOLD as usize],
        3,
        "остаток казны меньше цены клетки"
    );
    // Казна пополнилась — следующий заход досаживает оставшиеся шесть.
    w.set_resources(0, [0, 0, 0, 3 + 5 * 6, 0, 0]);
    run_to_tick(&mut w, 2402);
    assert_eq!(
        w.nodes_alive(),
        full,
        "остаток поля досеян следующим заходом"
    );
    assert_eq!(w.resources(0)[RES_GOLD as usize], 3, "и снова сдача в 3");
}

#[test]
fn a_reaped_cell_hands_the_harvester_over_to_the_next_one() {
    // `SendPeasantsToNextRes` (env/env.inc/ontagstates.inc:22-47, :84):
    // смерть клетки обнуляет ЦЕЛЬ приказа, но не сам приказ, и крестьянин тем
    // же тиком ищет следующий объект (miscext.script:291-303).
    let mut w = world_with(vec![peasant()], vec![mill()]);
    w.set_resources(0, [0, 0, 0, 1000, 0, 0]);
    let b = w.place_building(0, 0, Map::tile_center(30, 30)).unwrap();
    w.step(&[Command::SeedField { buildings: vec![b] }]);
    // Поле созревает 87.5 с — до этого добывать нечего.
    for _ in 0..1751 {
        w.step(&[]);
    }
    let ripe: Vec<usize> = (0..w.nodes.len())
        .filter(|&i| w.nodes[i].alive && w.nodes[i].raised())
        .collect();
    assert!(ripe.len() > 10, "поле созрело: {}", ripe.len());
    let target = sim::NodeId {
        index: ripe[0] as u32,
        generation: w.nodes[ripe[0]].generation,
    };
    let u = w.spawn(0, 0, w.nodes[ripe[0]].pos);
    w.step(&[Command::Gather {
        units: vec![u],
        node: target,
    }]);
    // Клетку под ним дожали подчистую.
    w.nodes[ripe[0]].field.as_mut().unwrap().transform = 0;
    w.nodes[ripe[0]].hits = -1;
    w.step(&[]);
    assert!(w.node(target).is_none(), "клетка исчезла из-под жнеца");
    w.step(&[]);
    match w.unit(u).unwrap().order {
        Order::Gather { node, .. } => assert_ne!(
            node.index, target.index,
            "жнец обязан взять соседнюю клетку, а не встать"
        ),
        other => panic!("приказ добычи потерян: {other:?}"),
    }
}

#[test]
fn harvesters_spread_over_the_field_and_never_run_out_of_work() {
    let mut w = world_with(vec![peasant()], vec![mill()]);
    w.set_resources(0, [0, 0, 0, 100_000, 0, 0]);
    let b = w.place_building(0, 0, Map::tile_center(30, 30)).unwrap();
    w.step(&[Command::SeedField { buildings: vec![b] }]);
    let full = w.nodes_alive();
    for _ in 0..1760 {
        w.step(&[]);
    }
    let first = (0..w.nodes.len())
        .find(|&i| w.nodes[i].alive && w.nodes[i].raised())
        .unwrap();
    let target = sim::NodeId {
        index: first as u32,
        generation: w.nodes[first].generation,
    };
    // Восемь жнецов получают ОДИН приказ на ОДНУ клетку — ровно как рамкой от
    // игрока. Разводит их сам поиск (`stocount`/`attcount`,
    // unit.script:4131-4145).
    let units: Vec<_> = (0..8)
        .map(|k| {
            w.spawn(
                0,
                0,
                Map::tile_center(25, 25) + V2::new(Fx::from_num(k) / 4, Fx::ZERO),
            )
        })
        .collect();
    w.step(&[Command::Gather {
        units: units.clone(),
        node: target,
    }]);
    let mut worst_same = 0usize;
    let mut min_distinct = units.len();
    // 25 минут игрового времени — два десятка заходов досева и не одна сотня
    // сжатых клеток.
    for t in 0..30_000 {
        w.step(&[]);
        let mut tgt: Vec<u32> = Vec::new();
        for u in &units {
            match w.unit(*u).expect("жнец жив").order {
                Order::Gather { node, .. } => tgt.push(node.index),
                other => panic!("тик {t}: жнец остался без работы ({other:?})"),
            }
        }
        let mut distinct = tgt.clone();
        distinct.sort_unstable();
        distinct.dedup();
        min_distinct = min_distinct.min(distinct.len());
        worst_same = worst_same.max(
            distinct
                .iter()
                .map(|k| tgt.iter().filter(|x| *x == k).count())
                .max()
                .unwrap_or(0),
        );
    }
    // На одной клетке не больше `gc_gameplay_resource_maxattackers_food = 3`
    // (dmscript.global:223).
    assert!(worst_same <= 3, "на одной клетке {worst_same} жнецов");
    assert!(min_distinct >= 4, "жнецы сбились в {min_distinct} клеток");
    // Досев держит поле живым: за 25 минут оно не съедено.
    assert!(
        w.nodes_alive() + 5 >= full,
        "поле истощилось: {} из {full}",
        w.nodes_alive()
    );
    assert!(w.resources(0)[RES_FOOD as usize] > 10_000, "еда идёт");
}

// ---- §3.3: залежи --------------------------------------------------------

#[test]
fn deposits_are_never_depleted_by_peasants() {
    let mut w = world_with(vec![peasant()], Vec::new());
    let n = w.spawn_resource_node(RES_GOLD, Map::tile_center(5, 5), 1);
    assert!(w.node(n).unwrap().is_deposit());
    let u = w.spawn(0, 0, Map::tile_center(5, 5));
    // Приказ добывать залежь: склада под золото нет, добыча не идёт.
    w.step(&[Command::Gather {
        units: vec![u],
        node: n,
    }]);
    for _ in 0..200 {
        w.step(&[]);
    }
    assert!(w.node(n).is_some(), "залежь не исчезает");
    assert_eq!(w.resources(0)[RES_GOLD as usize], 0);
}

// ---- Очередь приказов «внутрь» (баг владельца 6) ------------------------

/// ПКМ по шахте С Shift дописывает приказ в ХВОСТ: у оригинала очередь чистит
/// не `_unit_OrderGoInside` (он зовёт `_unit_AddOrder` с `bClearOrders = False`,
/// unit.script:5583), а вызывающий — и только по флагу
/// (`if (bClearOrders) then _unit_ClearOrders(goHnd)`, player.script:1340-1341).
/// На клике это `(not GetGUIShiftStateShift)` (onmousedown.inc:737).
#[test]
fn shift_queues_the_go_inside_order() {
    let mut w = world_with(vec![peasant()], vec![gold_mine()]);
    let b = w
        .place_building(0, 0, Map::tile_center(10, 10))
        .expect("шахта поставлена");
    let p = w.spawn(0, 0, Map::tile_center(10, 20));
    let waypoint = Map::tile_center(20, 20);
    w.step(&[Command::Move {
        units: vec![p],
        goal: waypoint,
        attack: false,
        dir: V2::ZERO,
    }]);
    w.step(&[Command::Enqueue {
        units: vec![p],
        order: sim::OrderRequest::GoInside { target: b },
    }]);
    let u = w.unit(p).unwrap();
    assert!(
        matches!(u.order, Order::Move { .. }),
        "движение обязано было уцелеть, а там {:?}",
        u.order
    );
    assert!(
        matches!(sim::orders::slot(u, 1), Order::GoInside { .. }),
        "приказ «внутрь» обязан был лечь в слот 1, а там {:?}",
        sim::orders::slot(u, 1)
    );
    // Наблюдаемое действие: сначала дошёл до путевой точки, потом зашёл.
    let mut seen_waypoint = false;
    for _ in 0..600 {
        w.step(&[]);
        if !seen_waypoint {
            if (w.unit(p).unwrap().pos - waypoint).len() < Fx::from_num(2) {
                seen_waypoint = true;
            }
            assert!(
                w.buildings[b.index as usize].inside.is_empty(),
                "зашёл в шахту, не дойдя до путевой точки"
            );
        }
    }
    assert!(seen_waypoint, "крестьянин не дошёл до путевой точки");
    assert_eq!(
        w.buildings[b.index as usize].inside.len(),
        1,
        "после движения крестьянин обязан был зайти в шахту"
    );
}

/// ПКМ по шахте БЕЗ Shift по-прежнему стирает очередь целиком.
#[test]
fn plain_go_inside_wipes_the_queue() {
    let mut w = world_with(vec![peasant()], vec![gold_mine()]);
    let b = w
        .place_building(0, 0, Map::tile_center(10, 10))
        .expect("шахта поставлена");
    let p = w.spawn(0, 0, Map::tile_center(10, 20));
    w.step(&[Command::Move {
        units: vec![p],
        goal: Map::tile_center(20, 20),
        attack: false,
        dir: V2::ZERO,
    }]);
    w.step(&[Command::GoInside {
        units: vec![p],
        target: b,
    }]);
    let u = w.unit(p).unwrap();
    assert!(matches!(u.order, Order::GoInside { .. }));
    assert_eq!(sim::orders::len(u), 1, "движение обязано было исчезнуть");
}

/// Кирпич N-K101, второе место проверки. Выпущенный из шахты идёт тем же
/// коридором выхода (`_unit_GoOutside` → `_unit_OrderLeave`,
/// unit.script:4476), значит и `gc_statetag_move_walk` у него тот же: тег
/// включается на постановке приказа (`execute_move`,
/// `units/unit.inc/ontagstates.inc:682-685`) и обязан стоять, пока юнит виден
/// (`lib/miscext.script:457-462`). До правки его гасило расталкивание
/// (`movement::separation_pass`), которое ходит по всем неиграбельным.
#[test]
fn the_released_peasant_walks_and_is_not_frozen_by_separation() {
    let (mut w, b) = mine_with_peasants(1);
    w.step(&[Command::ExitUnits {
        buildings: vec![b],
        amount: 1,
    }]);
    assert!(w.units[0].is_hidden_at_birth(), "путь ещё не пришёл");
    assert!(w.units[0].walking, "невидимая фаза — уже execute_move");
    let mut frames = 0;
    for _ in 0..200 {
        let prev = w.units[0].pos;
        w.step(&[]);
        if !w.units[0].is_being_born() {
            break;
        }
        frames += 1;
        assert!(
            w.units[0].walking,
            "кадр {frames} коридора: крестьянин идёт, а не стои́т"
        );
        assert_ne!(w.units[0].pos, prev, "кадр {frames}: и правда сдвинулся");
        assert_eq!(w.units[0].stand_ticks, 0, "идущий не копит standtime");
    }
    assert!(frames >= 2, "коридор длиннее одного кадра: {frames}");
    assert!(!w.units[0].is_being_born(), "коридор кончился");
}

// ---- N-K144: групповой приказ и резерв места --------------------------

/// Постановка кирпича: одна шахта, двадцать свободных крестьян, один ПКМ.
/// Приказ получают ровно `Min(maxinside − inside, |список|)` ближайших
/// (`player.script:1322`), остальные остаются свободными — никакого «отказа
/// всем». Пятеро доходят и прячутся, пятнадцать стоят с пустой очередью.
#[test]
fn twenty_peasants_one_click_exactly_capacity_goes_in() {
    let mut w = world_with(vec![peasant()], vec![gold_mine()]);
    w.set_sandbox(true);
    let b = w
        .place_building(0, 0, Map::tile_center(10, 10))
        .expect("шахта поставлена");
    let mut units = Vec::new();
    // Свободные крестьяне без наложения тел, чтобы поиск места отдыха
    // (miscext.script:636–658) не выдавал им собственные приказы Move.
    for i in 0..20 {
        units.push(w.spawn(0, 0, Map::tile_center(8 + i % 5, 14 + i / 5)));
    }
    for _ in 0..30 {
        w.step(&[]);
    }
    w.step(&[Command::GoInside {
        units: units.clone(),
        target: b,
    }]);
    let bi = b.index as usize;
    let going = w
        .units
        .iter()
        .filter(|u| matches!(u.order, Order::GoInside { .. }))
        .count();
    assert_eq!(going, 5, "приказ получают ровно вместимость");
    assert_eq!(mine::reserved(&w, bi), 5);
    for _ in 0..600 {
        w.step(&[]);
    }
    assert_eq!(w.buildings[bi].inside.len(), 5, "внутрь зашли ровно пятеро");
    let idle = w
        .units
        .iter()
        .filter(|u| u.order == Order::Idle && !u.is_inside() && u.is_playable())
        .count();
    assert_eq!(idle, 15, "лишние остались свободными снаружи");
}

/// Резерв — на КАЖДЫЙ приказ `gotomine` в ЛЮБОМ слоте очереди:
/// `insidereserved += 1` в `_unit_OrderGoInside` (unit.script:5576),
/// `-= 1` в `_unit_ClearOrder` по типу приказа слота (`:2767-2775`), которую
/// `_unit_ClearOrders` зовёт для всех `gc_obj_MaxOrderCount` слотов
/// (`:2874-2878`). Пятеро идущих в дальнюю точку с GoInside В ХВОСТЕ очереди
/// (Shift) держат все пять мест: второму выделению шахта места не даёт, и
/// внутрь в итоге заходят пятеро, а не десять с выбросом лишних.
#[test]
fn queued_go_inside_orders_hold_the_reserve() {
    let mut w = world_with(vec![peasant()], vec![gold_mine()]);
    let b = w
        .place_building(0, 0, Map::tile_center(10, 10))
        .expect("шахта поставлена");
    let bi = b.index as usize;
    let far = Map::tile_center(40, 40);
    let first: Vec<_> = (0..5)
        .map(|_| w.spawn(0, 0, Map::tile_center(10, 14)))
        .collect();
    w.step(&[Command::Move {
        units: first.clone(),
        goal: far,
        attack: false,
        dir: V2::ZERO,
    }]);
    w.step(&[Command::Enqueue {
        units: first.clone(),
        order: sim::OrderRequest::GoInside { target: b },
    }]);
    for id in &first {
        let u = w.unit(*id).unwrap();
        assert!(matches!(u.order, Order::Move { .. }), "текущий — ход");
        assert!(
            matches!(sim::orders::slot(u, 1), Order::GoInside { .. }),
            "вход — в хвосте"
        );
    }
    assert_eq!(
        mine::reserved(&w, bi),
        5,
        "пять мест держат очереди (unit.script:5576)"
    );
    let second: Vec<_> = (0..5)
        .map(|_| w.spawn(0, 0, Map::tile_center(10, 13)))
        .collect();
    w.step(&[Command::GoInside {
        units: second.clone(),
        target: b,
    }]);
    for id in &second {
        assert_eq!(
            w.unit(*id).unwrap().order,
            Order::Idle,
            "мест нет — приказа нет"
        );
    }
    // Ход отменён — резерв вернулся вместе со снятыми приказами (`:2767-2775`).
    w.step(&[Command::Stop {
        units: first.clone(),
    }]);
    assert_eq!(mine::reserved(&w, bi), 0);
}
