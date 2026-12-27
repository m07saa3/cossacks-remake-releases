//! Приказы и поведение (`sim.order-queue`, `sim.attack-target`,
//! `sim.move-idir`, `sim.stance`) — пакет Я4.
//!
//! Спека — `docs/spec/orders.md`, разбор — `docs/design/ya4-orders.md`.
//! Планка сверки — **data**: каждое число со ссылкой `файл:строка` на скрипты
//! оригинала, допуск ноль. Юнит-тесты самой очереди (ёмкость, уплотнение,
//! потеря хвоста, смена владельца) живут рядом с алгоритмом —
//! `crates/sim/src/orders.rs`; здесь сценарные, через `World::step`.

use sim::class::{UnitClass, WeaponClass};
use sim::orders::{self, MAX_ORDERS};
use sim::scenario::{self, CLASS_MUSKETEER, CLASS_PIKEMAN};
use sim::{Command, Fx, Map, Order, OrderRequest, Target, UnitId, World, V2};

fn ratio(n: i64, d: i64) -> Fx {
    Fx::from_num(n) / Fx::from_num(d)
}

fn at(x: i64, y: i64) -> V2 {
    V2::new(Fx::from_num(x), Fx::from_num(y))
}

fn world() -> World {
    World::new(1, Map::open(64, 64), scenario::m1_classes())
}

/// Полшага сетки СБОРНОЙ группы, тайлы: шаг `unitRadius*4 = 40 px`
/// (`group.script:141-142`), половина = 20 px = 0.375 тайла. Ровно на столько
/// точка приказа отстоит от места, куда встанет одиночный юнит: у оригинала
/// точка приказа — ПЕРЕДНЯЯ КРОМКА строя (`writemove.inc:88`,
/// `docs/spec/orders.md` §7.5).
const HALF_CELL: Fx = Fx::lit("0.375");

/// Фронт «на восток» / «на юг» — явный `dir` приказа, чтобы место остановки не
/// зависело от того, где юнит стоял в момент команды.
fn east() -> V2 {
    V2::new(Fx::ONE, Fx::ZERO)
}

fn south() -> V2 {
    V2::new(Fx::ZERO, Fx::ONE)
}

fn goal_of(w: &World, id: UnitId, slot: usize) -> Option<V2> {
    match orders::slot(w.unit(id)?, slot) {
        Order::Move { goal, .. } => Some(goal),
        _ => None,
    }
}

// ---- sim.order-queue -----------------------------------------------------

/// ПКМ БЕЗ Shift сносит очередь (`bClearOrders`, `writemove.inc:122-123`),
/// ПКМ С Shift дописывает приказ в хвост (`addord = GetGUIShiftStateShift`,
/// `onmousedown.inc:858`). Оба приказа — из одной точки вставки
/// `_unit_AddOrder` (`unit.script:4304`).
#[test]
fn shift_appends_and_plain_click_replaces() {
    let mut w = world();
    let u = w.spawn(0, CLASS_PIKEMAN, at(10, 10));

    w.step(&[Command::Move {
        units: vec![u],
        goal: at(20, 10),
        attack: false,
        dir: east(),
    }]);
    assert_eq!(orders::len(w.unit(u).unwrap()), 1);

    w.step(&[Command::Enqueue {
        units: vec![u],
        order: OrderRequest::Move {
            goal: at(20, 30),
            attack: false,
            dir: south(),
        },
    }]);
    assert_eq!(orders::len(w.unit(u).unwrap()), 2, "Shift дописывает");
    assert_eq!(goal_of(&w, u, 0).unwrap().x, Fx::from_num(20) - HALF_CELL);
    assert_eq!(goal_of(&w, u, 1).unwrap().y, Fx::from_num(30) - HALF_CELL);

    w.step(&[Command::Move {
        units: vec![u],
        goal: at(5, 5),
        attack: false,
        dir: east(),
    }]);
    assert_eq!(
        orders::len(w.unit(u).unwrap()),
        1,
        "ПКМ без Shift сносит очередь целиком"
    );
    assert_eq!(goal_of(&w, u, 0).unwrap().x, Fx::from_num(5) - HALF_CELL);
}

/// Двенадцать слотов (`gc_obj_MaxOrderCount = 12`, `dmscript.global:113`);
/// тринадцатый Shift-приказ теряется МОЛЧА (`if (ind>=0)`,
/// `unit.script:4358`) и очередь не портит.
#[test]
fn thirteenth_shift_order_is_lost_silently() {
    let mut w = world();
    let u = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    for k in 0..13 {
        w.step(&[Command::Enqueue {
            units: vec![u],
            order: OrderRequest::Move {
                goal: at(20 + k, 10),
                attack: false,
                dir: east(),
            },
        }]);
    }
    assert_eq!(orders::len(w.unit(u).unwrap()), MAX_ORDERS);
    assert_eq!(
        goal_of(&w, u, 11).unwrap().x,
        Fx::from_num(31) - HALF_CELL,
        "последним остался 12-й приказ, а не 13-й"
    );
}

/// Очередь ДВИЖЕТСЯ: дойдя до точки первого приказа, юнит берётся за второй.
/// У оригинала снятие исполненного приказа делает `OnEndPointReached`
/// (`onendpointreached.inc:56`, `:64`).
#[test]
fn queue_advances_when_the_move_is_done() {
    let mut w = world();
    let u = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    w.step(&[Command::Move {
        units: vec![u],
        goal: at(13, 10),
        attack: false,
        dir: east(),
    }]);
    w.step(&[Command::Enqueue {
        units: vec![u],
        order: OrderRequest::Move {
            goal: at(13, 16),
            attack: false,
            dir: south(),
        },
    }]);
    assert_eq!(orders::len(w.unit(u).unwrap()), 2);

    // 3 тайла при 1.2 тайла/с — примерно 50 тиков, плюс доворот.
    for _ in 0..200 {
        w.step(&[]);
        if orders::len(w.unit(u).unwrap()) == 1 {
            break;
        }
    }
    assert_eq!(
        orders::len(w.unit(u).unwrap()),
        1,
        "первый приказ обязан сняться и запустить второй"
    );
    assert_eq!(goal_of(&w, u, 0).unwrap().y, Fx::from_num(16) - HALF_CELL);

    // И второй приказ действительно исполняется — юнит поехал вниз.
    let y0 = w.unit(u).unwrap().pos.y;
    for _ in 0..40 {
        w.step(&[]);
    }
    assert!(
        w.unit(u).unwrap().pos.y > y0,
        "после смены приказа юнит должен пойти к новой точке"
    );
}

/// `Command::Stop` = `_unit_Stop` (`unit.script:4767-4774`): очередь сносится
/// ЦЕЛИКОМ, а не «текущий приказ».
#[test]
fn stop_clears_the_whole_queue() {
    let mut w = world();
    let u = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    for k in 0..4 {
        w.step(&[Command::Enqueue {
            units: vec![u],
            order: OrderRequest::Move {
                goal: at(20 + k, 10),
                attack: false,
                dir: V2::ZERO,
            },
        }]);
    }
    assert_eq!(orders::len(w.unit(u).unwrap()), 4);
    w.step(&[Command::Stop { units: vec![u] }]);
    assert_eq!(orders::len(w.unit(u).unwrap()), 0);
    assert!(matches!(w.unit(u).unwrap().order, Order::Idle));
}

#[test]
fn stop_interrupts_an_active_attack_clip_and_preserves_stance_flags() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    w.units[a.index as usize].facing = east();
    let b = w.spawn(
        1,
        CLASS_PIKEMAN,
        at(10, 10) + V2::new(ratio(7, 10), Fx::ZERO),
    );
    w.step(&[
        Command::SearchEnemy {
            units: vec![b],
            on: false,
        },
        Command::StandGround {
            units: vec![b],
            on: true,
        },
        Command::Attack {
            units: vec![a],
            target: Target::Unit(b),
        },
        Command::Enqueue {
            units: vec![a],
            order: OrderRequest::Move {
                goal: at(20, 10),
                attack: false,
                dir: east(),
            },
        },
    ]);
    for _ in 0..30 {
        if w.unit(a).unwrap().attack_state.is_some() {
            break;
        }
        w.step(&[]);
    }
    let u = w.unit(a).unwrap();
    assert!(u.attack_state.is_some() && u.clip_ticks > 1);
    let hp = w.unit(b).unwrap().hp;
    let before = u.pos;
    let cooldown = u.cooldown;
    // Stop разрешает последующий самопоиск, но он не должен маскировать
    // отмену текущего action_attack в самом тике Stop.
    w.units[a.index as usize].search_timer = 5;
    w.step(&[Command::Stop { units: vec![a] }]);
    let u = w.unit(a).unwrap();
    assert!(matches!(u.order, Order::Idle));
    assert!(u.queue.is_empty());
    assert_eq!(u.chase, None);
    assert_eq!(u.pos, before);
    assert!(!u.walking);
    assert_eq!(u.attack_state, None);
    assert_eq!(u.clip_ticks, 0);
    assert!(u.weapon_ready);
    assert!(u.search_enemy && !u.stand_ground);
    assert_eq!(u.cooldown, cooldown.saturating_sub(1));
    assert_eq!(w.unit(b).unwrap().hp, hp);
}

#[test]
fn stop_and_reissue_attack_cannot_shorten_the_melee_hit_interval() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    let b = w.spawn(
        1,
        CLASS_PIKEMAN,
        at(10, 10) + V2::new(ratio(7, 10), Fx::ZERO),
    );
    let attack = Command::Attack {
        units: vec![a],
        target: Target::Unit(b),
    };
    w.step(&[
        Command::SearchEnemy {
            units: vec![b],
            on: false,
        },
        attack.clone(),
    ]);
    for _ in 0..40 {
        if w.unit(a).unwrap().strike_seq > 0 {
            break;
        }
        w.step(&[]);
    }
    let u = w.unit(a).unwrap();
    let seq = u.strike_seq;
    let remaining = u.cooldown;
    assert!(seq > 0 && remaining > 2);
    assert_eq!(u.clip_ticks, remaining);
    w.units[a.index as usize].search_timer = 5;
    w.step(&[Command::Stop { units: vec![a] }]);
    assert_eq!(w.unit(a).unwrap().attack_state, None);
    assert_eq!(w.unit(a).unwrap().cooldown, remaining - 1);
    w.step(&[attack]);
    assert_eq!(w.unit(a).unwrap().strike_seq, seq);
    for _ in 2..remaining - 1 {
        w.step(&[]);
        assert_eq!(w.unit(a).unwrap().strike_seq, seq);
    }
    w.step(&[]);
    assert_eq!(w.unit(a).unwrap().strike_seq, seq + 1);
}

// ---- sim.attack-target ---------------------------------------------------

/// §11 п. 5: lock-target против автозахвата. У пикинёра `searchradius`
/// 13.125 тайла (`unit.script:636`), цель — на 25 тайлах.
///
/// Приказ игрока — всегда lock (`bLockTrg = True`, `player.script:1415`),
/// значит предела преследования нет (`allowChaseTarget := (dist <=
/// searchradius) or bLockTarget`, `unit.script:8088`): юнит идёт к цели.
#[test]
fn player_attack_order_chases_without_a_distance_limit() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(5, 32));
    let b = w.spawn(1, CLASS_PIKEMAN, at(30, 32));
    let detect = w.classes[CLASS_PIKEMAN as usize]
        .weapon
        .as_ref()
        .unwrap()
        .detect;
    assert!(
        Fx::from_num(25) > detect,
        "цель обязана быть ДАЛЬШЕ searchradius (13.125)"
    );

    w.step(&[Command::Attack {
        units: vec![a],
        target: Target::Unit(b),
    }]);
    assert!(matches!(
        w.unit(a).unwrap().order,
        Order::Attack { lock: true, .. }
    ));
    let x0 = w.unit(a).unwrap().pos.x;
    for _ in 0..40 {
        w.step(&[]);
    }
    let u = w.unit(a).unwrap();
    assert!(matches!(u.order, Order::Attack { .. }), "приказ жив");
    assert_eq!(u.chase, Some(Target::Unit(b)), "цель держится");
    assert!(u.pos.x > x0 + Fx::ONE, "юнит идёт к цели через полкарты");
}

/// Новая STO допускает погоню за пределами поиска (`unit.script:8099–8100`).
/// Стабильная неподвижная цель удерживается; движение цели вне поиска
/// может снять незалоченный приказ (`unit.script:8102–8118`).
#[test]
fn auto_acquired_attack_order_chases_new_and_stationary_target_beyond_search_radius() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(5, 32));
    let b = w.spawn(1, CLASS_PIKEMAN, at(30, 32));
    // Приказ автозахвата ставится прямо: команды «атаковать без lock» у
    // игрока нет — её и в оригинале нет (player.script всегда шлёт True).
    if let Some(u) = w.units.get_mut(a.index as usize) {
        orders::add(
            u,
            Order::Attack {
                target: Target::Unit(b),
                lock: false,
            },
            true,
            false,
        );
    }
    let x0 = w.unit(a).unwrap().pos.x;
    for _ in 0..3 {
        w.step(&[]);
    }
    assert_eq!(w.unit(a).unwrap().chase, Some(Target::Unit(b)));
    assert!(w.unit(a).unwrap().pos.x > x0);
    // unit.script:8094–8100: сравниваются конечные точки пути.
    // Один walking при том же конце его не меняет.
    w.units[b.index as usize].walking = true;
    w.step(&[]);
    assert_eq!(w.unit(a).unwrap().chase, Some(Target::Unit(b)));
    // move_idle вынуждает пересчитать STP. На границе 0,125 путь остаётся.
    w.units[a.index as usize].walking = false;
    w.units[b.index as usize].pos.x += Fx::ONE / 8;
    w.step(&[]);
    assert_eq!(w.unit(a).unwrap().chase, Some(Target::Unit(b)));
    // unit.script:8051–8068: на дистанции 25 порог пересчёта равен 4.
    w.units[b.index as usize].pos.x = Fx::from_num(30) + Fx::ONE / 4;
    w.step(&[]);
    assert_eq!(w.unit(a).unwrap().chase, Some(Target::Unit(b)));
    w.units[b.index as usize].pos.x = Fx::from_num(34);
    w.step(&[]);
    assert_eq!(w.unit(a).unwrap().chase, Some(Target::Unit(b)));
    w.step(&[
        Command::Enqueue {
            units: vec![a],
            order: OrderRequest::Move {
                goal: at(5, 48),
                attack: false,
                dir: south(),
            },
        },
        Command::Enqueue {
            units: vec![a],
            order: OrderRequest::Move {
                goal: at(15, 48),
                attack: false,
                dir: east(),
            },
        },
    ]);
    let next = orders::slot(w.unit(a).unwrap(), 1);
    let tail = orders::slot(w.unit(a).unwrap(), 2);
    let before = w.unit(a).unwrap().pos;
    w.units[b.index as usize].pos.x += Fx::ONE / 4;
    w.step(&[]);
    let unit = w.unit(a).unwrap();
    assert_eq!(unit.chase, None);
    assert_eq!(unit.order, next);
    assert_eq!(unit.queue, [tail]);
    assert!(unit.pos.y > before.y);
}

#[test]
fn background_chase_keeps_the_projected_endpoint_until_the_projection_changes() {
    let mut w = world();
    for y in 0..64 {
        w.map.set_blocked(14, y, true);
    }
    let a = w.spawn(0, CLASS_PIKEMAN, at(5, 32));
    w.step(&[Command::Move {
        units: vec![a],
        goal: at(5, 48),
        attack: true,
        dir: south(),
    }]);
    // Конец предыдущего марша не должен участвовать в проверке новой STO.
    let march = w.unit(a).unwrap().order;
    let b = w.spawn(1, CLASS_PIKEMAN, at(10, 32));
    w.units[a.index as usize].search_timer = 0;
    w.step(&[]);
    assert_eq!(w.unit(a).unwrap().chase, Some(b.into()));
    // Проекция меняется ещё внутри радиуса поиска, когда цель
    // пересекает границу. Затем цель уходит за предел поиска.
    w.units[b.index as usize].pos = at(17, 32);
    w.step(&[]);
    w.units[b.index as usize].pos = at(19, 32);
    w.step(&[Command::Enqueue {
        units: vec![a],
        order: OrderRequest::Move {
            goal: at(15, 48),
            attack: false,
            dir: east(),
        },
    }]);
    let tail = orders::slot(w.unit(a).unwrap(), 1);
    let before = w.unit(a).unwrap().pos;
    w.step(&[]);
    assert_eq!(w.unit(a).unwrap().chase, Some(b.into()));
    assert!(w.unit(a).unwrap().pos.x > before.x);
    w.units[b.index as usize].pos.y += Fx::ONE;
    w.step(&[]);
    let unit = w.unit(a).unwrap();
    assert_eq!(unit.chase, None);
    assert_eq!(unit.order, march);
    assert_eq!(unit.queue, [tail]);
}

/// Долг пакета Я3: «мортира с `searchradius = 0` роняет даже явную цель».
/// У мортиры `SetObjBaseSearchBuildVisionScore(..., 0, ...)`
/// (`unit.script:1781`), поэтому гистерезис автозахвата (`2×detect = 0`)
/// сбрасывал цель на первом же тике. Приказ игрока — lock-target, у которого
/// предела нет вовсе (`unit.script:8088`): цель обязана держаться.
#[test]
fn mortar_keeps_the_ordered_target_with_zero_search_radius() {
    // Класс-имитация мортиры: детект 0, дальность боя большая.
    let mut classes = scenario::m1_classes();
    let mortar = {
        let mut c: UnitClass = classes[CLASS_MUSKETEER as usize].clone();
        c.sid = "mortar-like".into();
        let w = c.weapon.as_mut().unwrap();
        w.detect = Fx::ZERO;
        w.range_min = Fx::ZERO;
        w.range_max = Fx::from_num(10);
        c
    };
    classes.push(mortar);
    let mortar_class = (classes.len() - 1) as u16;
    let mut w = World::new(1, Map::open(64, 64), classes);
    // Класс склонирован с мушкетёра, а его выстрел с пакета Ядро-1 стоит
    // 2 железа и 4 угля (unit.script:776-777) — без казны не выстрелит.
    w.set_resources(0, [1000; sim::NUM_RESOURCES]);

    let m = w.spawn(0, mortar_class, at(10, 32));
    let t = w.spawn(1, CLASS_PIKEMAN, at(16, 32));
    // Сцена проверяет удержание прописанной цели, без задержки доворота.
    w.units[m.index as usize].facing = east();
    assert_eq!(
        w.classes[mortar_class as usize]
            .weapon
            .as_ref()
            .unwrap()
            .detect,
        Fx::ZERO
    );

    w.step(&[Command::Attack {
        units: vec![m],
        target: Target::Unit(t),
    }]);
    for _ in 0..30 {
        w.step(&[]);
        assert_eq!(
            w.unit(m).unwrap().chase,
            Some(Target::Unit(t)),
            "цель приказа не должна теряться при searchradius = 0"
        );
    }
    assert!(
        w.unit(t).unwrap().hp < 90,
        "и цель обязана получать урон, а не стоять невредимой"
    );
}

/// Смерть цели снимает приказ `attackobj` (`miscext.script:307-315`) и
/// запускает следующий приказ очереди.
#[test]
fn dead_target_drops_the_attack_order_and_starts_the_next() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    let b = w.spawn(1, CLASS_PIKEMAN, at(11, 10));
    w.step(&[Command::Attack {
        units: vec![a],
        target: Target::Unit(b),
    }]);
    w.step(&[Command::Enqueue {
        units: vec![a],
        order: OrderRequest::Move {
            goal: at(10, 20),
            attack: false,
            dir: south(),
        },
    }]);
    assert_eq!(orders::len(w.unit(a).unwrap()), 2);
    w.kill(b);
    w.step(&[]);
    assert_eq!(orders::len(w.unit(a).unwrap()), 1);
    assert_eq!(goal_of(&w, a, 0).unwrap().y, Fx::from_num(20) - HALF_CELL);
}

/// Приказ атаки насильно снимает «держать позицию» и включает «атаковать»
/// (`_unit_ListSetStandGround(..., false)` / `_unit_ListSetSearchEnemy(...,
/// true)`, `player.script:1404-1405`, поля — `:1412-1413`).
#[test]
fn attack_order_forces_the_stance_flags() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    let b = w.spawn(1, CLASS_PIKEMAN, at(12, 10));
    w.step(&[
        Command::StandGround {
            units: vec![a],
            on: true,
        },
        Command::SearchEnemy {
            units: vec![a],
            on: false,
        },
    ]);
    assert!(w.unit(a).unwrap().stand_ground);
    assert!(!w.unit(a).unwrap().search_enemy);

    w.step(&[Command::Attack {
        units: vec![a],
        target: Target::Unit(b),
    }]);
    assert!(!w.unit(a).unwrap().stand_ground, "hold снимается приказом");
    assert!(w.unit(a).unwrap().search_enemy, "«атаковать» включается");
}

// ---- sim.stance ----------------------------------------------------------

/// §8.1: дефолт при рождении — «свободная позиция + атаковать»
/// (`unit.script:2692-2693`).
#[test]
fn birth_defaults_are_free_position_and_attack() {
    let mut w = world();
    let u = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    let u = w.unit(u).unwrap();
    assert!(!u.stand_ground, "bstandground := False (unit.script:2692)");
    assert!(u.search_enemy, "bsearchenemy := True (unit.script:2693)");
}

/// Флаги НЕЗАВИСИМЫ: четыре кнопки HUD, а не три режима
/// (`showunitcontrol.inc:1475`, `1492`, `1494`, `1495`). Проверяем все
/// четыре комбинации.
#[test]
fn the_two_stance_flags_are_independent() {
    let mut w = world();
    let u = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    for (hold, seek) in [(false, true), (true, true), (true, false), (false, false)] {
        w.step(&[
            Command::StandGround {
                units: vec![u],
                on: hold,
            },
            Command::SearchEnemy {
                units: vec![u],
                on: seek,
            },
        ]);
        let s = w.unit(u).unwrap();
        assert_eq!((s.stand_ground, s.search_enemy), (hold, seek));
    }
}

/// `bsearchenemy = False` выключает весь блок поиска врага
/// (`units/unit.inc/nothing.inc:181`): юнит с врагом под носом цели не
/// заводит и не стреляет.
#[test]
fn disabled_attack_stops_target_search() {
    let mut w = world();
    let a = w.spawn(0, CLASS_MUSKETEER, at(10, 32));
    let b = w.spawn(1, CLASS_PIKEMAN, at(20, 32));
    w.units[b.index as usize].search_enemy = false;
    w.step(&[Command::SearchEnemy {
        units: vec![a],
        on: false,
    }]);
    for _ in 0..120 {
        w.step(&[]);
    }
    assert_eq!(w.unit(a).unwrap().chase, None, "цель не ищется");
    assert_eq!(w.unit(b).unwrap().hp, 90, "и выстрела не было");

    // Обратно включили — цель находится.
    w.step(&[Command::SearchEnemy {
        units: vec![a],
        on: true,
    }]);
    for _ in 0..16 {
        w.step(&[]);
    }
    assert_eq!(w.unit(a).unwrap().chase, Some(Target::Unit(b)));
}

/// `bsearchenemy = False` отменяет и КОНТРАТАКУ (`miscext2.script:481`):
/// обстрелянный юнит не отвечает.
#[test]
fn disabled_attack_blocks_the_counterattack() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    let b = w.spawn(1, CLASS_PIKEMAN, at(107, 100));
    // Жертва рядом, но с выключенным поиском.
    let victim = w.spawn(1, CLASS_PIKEMAN, at(11, 10));
    w.units[a.index as usize].facing = east();
    let _ = b;
    w.step(&[Command::SearchEnemy {
        units: vec![victim],
        on: false,
    }]);
    w.step(&[Command::Attack {
        units: vec![a],
        target: Target::Unit(victim),
    }]);
    for _ in 0..12 {
        w.step(&[]);
    }
    assert!(w.unit(victim).unwrap().hp < 90, "по жертве бьют");
    assert_eq!(
        w.unit(victim).unwrap().chase,
        None,
        "но она не отвечает: bsearchenemy = False"
    );
}

/// §11 п. 6 (hold position): при `bstandground` и цели вне дальности оружия
/// приказ `attackobj` СНИМАЕТСЯ, а юнит остаётся стоять
/// (`unit.script:8155-8163`). Заметить это можно только выставив hold ПОСЛЕ
/// приказа — сам приказ атаки флаг снимает (`player.script:1412`).
#[test]
fn hold_position_drops_an_out_of_range_attack_order() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(10, 32));
    let b = w.spawn(1, CLASS_PIKEMAN, at(20, 32));
    w.step(&[Command::Attack {
        units: vec![a],
        target: Target::Unit(b),
    }]);
    assert!(matches!(w.unit(a).unwrap().order, Order::Attack { .. }));

    w.step(&[Command::StandGround {
        units: vec![a],
        on: true,
    }]);
    let pos = w.unit(a).unwrap().pos;
    w.step(&[]);
    assert!(
        matches!(w.unit(a).unwrap().order, Order::Idle),
        "hold снимает приказ по недостижимой цели"
    );
    assert_eq!(w.unit(a).unwrap().pos, pos, "и юнит не делает ни шага");

    // Тот же юнит без hold — идёт к цели.
    w.step(&[
        Command::StandGround {
            units: vec![a],
            on: false,
        },
        Command::Attack {
            units: vec![a],
            target: Target::Unit(b),
        },
    ]);
    for _ in 0..20 {
        w.step(&[]);
    }
    assert!(w.unit(a).unwrap().pos.x > pos.x, "без hold — идёт");
}

// ---- sim.move-idir -------------------------------------------------------

/// §11 п. 7: приказ Move несёт фронт (`TOrderInfo.dir`,
/// `unit.script:4409-4423`), и дойдя до точки юнит на него доворачивается.
/// Порог доворота — `EpsilonAngle = 10°` (`objects/ref/refunit.prop:192`),
/// шаг пехоты `rotatespeed·2.225 = 11.125°` за тик (`dmscript.global:622`,
/// `unit.script:10996`).
#[test]
fn arrived_unit_turns_to_the_order_front() {
    let mut w = world();
    let u = w.spawn(0, CLASS_PIKEMAN, at(32, 32));
    // Приказ на восток: фронт = normalize(goal − центр группы) = (+1, 0).
    w.step(&[Command::Move {
        units: vec![u],
        goal: at(35, 32),
        attack: false,
        dir: V2::ZERO,
    }]);
    let Order::Move { dir, .. } = w.unit(u).unwrap().order else {
        panic!("приказ Move");
    };
    assert_eq!(dir, V2::new(Fx::ONE, Fx::ZERO), "фронт приказа — на восток");

    for _ in 0..200 {
        w.step(&[]);
        if matches!(w.unit(u).unwrap().order, Order::Move { arrived: true, .. }) {
            break;
        }
    }
    let f = w.unit(u).unwrap().facing;
    // cos 10° = 0.98480775; юнит смотрит на восток с точностью до порога.
    assert!(
        f.x > ratio(9848, 10000),
        "после прихода юнит смотрит по фронту приказа, facing = {f:?}"
    );
}

/// Юнит, идущий НА ЗАПАД, при рождении смотрит на юг (0, 1): доворот после
/// прихода обязан развернуть его на запад. Считаем тики доворота: остаток
/// 90°, порог 10°, шаг 11.125° ⇒ `ceil(80/11.125) = 8` тиков.
#[test]
fn turn_after_arrival_costs_the_expected_ticks() {
    let mut w = world();
    let u = w.spawn(0, CLASS_PIKEMAN, at(32, 32));
    // Ставим юнита уже «пришедшим», лицом на юг, с фронтом приказа на запад.
    let west = V2::new(-Fx::ONE, Fx::ZERO);
    if let Some(unit) = w.units.get_mut(u.index as usize) {
        unit.facing = V2::new(Fx::ZERO, Fx::ONE);
        orders::add(
            unit,
            Order::Move {
                goal: at(32, 32),
                field: at(32, 32),
                loose_slot: false,
                attack: false,
                arrived: true,
                dir: west,
                landing: false,
                runaway: false,
            },
            true,
            false,
        );
    }
    let mut ticks = 0;
    for _ in 0..40 {
        w.step(&[]);
        ticks += 1;
        let f = w.unit(u).unwrap().facing;
        // dot(facing, west) >= cos 10°
        if -f.x >= ratio(9848, 10000) {
            break;
        }
    }
    assert_eq!(ticks, 8, "ceil((90 − 10)/11.125) = 8 тиков доворота");
}

/// Отряд разворачивается фронтом приказа целиком: `TSquad.fDirX/fDirZ`
/// (`writemove.inc:51-52`) едет в `TOrderInfo.dir` каждому солдату.
#[test]
fn squad_move_puts_the_squad_front_into_every_order() {
    let mut w = world();
    let officer = w.spawn(0, scenario::CLASS_OFFICER, at(10, 10));
    let drummer = w.spawn(0, scenario::CLASS_DRUMMER, at(11, 10));
    // Пятнадцать — самая малая пехотная маска (`LINE15`,
    // country.script:2404); меньшим составом отряд не собирается вовсе.
    let soldiers: Vec<UnitId> = (0..15)
        .map(|k| w.spawn(0, CLASS_PIKEMAN, at(10 + k, 12)))
        .collect();
    w.step(&[Command::FormSquad {
        officer,
        drummer,
        soldiers: soldiers.clone(),
        kind: sim::FormationKind::Line,
    }]);
    w.step(&[Command::Move {
        units: vec![officer],
        goal: at(40, 11),
        attack: false,
        dir: V2::ZERO,
    }]);
    let squad_dir = {
        let s = w.unit(officer).unwrap().squad.unwrap();
        w.squads[s as usize].dir
    };
    for id in soldiers.iter().chain([&officer, &drummer]) {
        let Order::Move { dir, .. } = w.unit(*id).unwrap().order else {
            panic!("приказ Move у члена отряда");
        };
        assert_eq!(dir, squad_dir, "фронт приказа = фронт отряда");
    }
}

// ---- «оружие в руках» (фидбек владельца) ---------------------------------

/// Обычный марш убирает оружие (`gc_statetag_weapon_none`,
/// `miscext.script:623`), attack-move достаёт его СРАЗУ, в момент приказа
/// (`gc_statetag_weapon_0`, `miscext.script:626`) — до всякого контакта.
/// Клиент по этому флагу выбирает `walk`/`walk0` (`unit.script:10928-10940`).
#[test]
fn attack_move_draws_the_weapon_at_once() {
    let mut w = world();
    let u = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    assert!(
        !w.unit(u).unwrap().weapon_ready,
        "при рождении weapon_none (units/unit.inc/initial.inc:186)"
    );

    w.step(&[Command::Move {
        units: vec![u],
        goal: at(20, 10),
        attack: false,
        dir: V2::ZERO,
    }]);
    assert!(
        !w.unit(u).unwrap().weapon_ready,
        "обычный Move: weapon_none (miscext.script:623)"
    );

    w.step(&[Command::Move {
        units: vec![u],
        goal: at(20, 10),
        attack: true,
        dir: V2::ZERO,
    }]);
    assert!(
        w.unit(u).unwrap().weapon_ready,
        "attack-move: weapon_0 сразу, без врага рядом (miscext.script:626)"
    );
    assert_eq!(w.unit(u).unwrap().chase, None, "и это ещё не бой");
}

#[test]
fn attack_move_to_empty_ground_finishes_in_march_stance_and_can_fight_again() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    w.step(&[Command::Move {
        units: vec![a],
        goal: at(15, 10),
        attack: true,
        dir: east(),
    }]);
    assert!(w.unit(a).unwrap().weapon_ready);
    for _ in 0..300 {
        w.step(&[]);
        if !w.unit(a).unwrap().weapon_ready {
            break;
        }
    }
    let u = w.unit(a).unwrap();
    assert!(matches!(
        u.order,
        Order::Move {
            arrived: true,
            attack: false,
            ..
        }
    ));
    assert!(!u.weapon_ready);
    assert_eq!(u.chase, None);
    let pos = u.pos;
    let b = w.spawn(1, CLASS_PIKEMAN, pos + at(3, 0));
    for _ in 0..20 {
        w.step(&[]);
        if w.unit(a).unwrap().chase.is_some() {
            break;
        }
    }
    assert_eq!(w.unit(a).unwrap().chase, Some(Target::Unit(b)));
    assert!(w.unit(a).unwrap().weapon_ready);
}

#[test]
fn attack_move_finishes_before_queued_attack_on_real_target() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    let b = w.spawn(1, CLASS_PIKEMAN, at(45, 10));
    w.step(&[
        Command::Move {
            units: vec![a],
            goal: at(15, 10),
            attack: true,
            dir: east(),
        },
        Command::Enqueue {
            units: vec![a],
            order: OrderRequest::Attack {
                target: Target::Unit(b),
            },
        },
    ]);
    assert!(matches!(
        w.unit(a).unwrap().order,
        Order::Move { attack: true, .. }
    ));
    for _ in 0..300 {
        w.step(&[]);
        if matches!(w.unit(a).unwrap().order, Order::Attack { .. }) {
            break;
        }
    }
    let u = w.unit(a).unwrap();
    assert!(matches!(u.order, Order::Attack { target: Target::Unit(t), lock: true } if t == b));
    assert!(u.weapon_ready);
    w.step(&[]);
    assert_eq!(w.unit(a).unwrap().chase, Some(Target::Unit(b)));
    assert!(w.unit(a).unwrap().weapon_ready);
    w.step(&[Command::Move {
        units: vec![a],
        goal: at(10, 20),
        attack: false,
        dir: south(),
    }]);
    let u = w.unit(a).unwrap();
    assert!(matches!(u.order, Order::Move { attack: false, .. }));
    assert!(!u.weapon_ready);
    assert_eq!(u.chase, None);
    assert!(u.queue.is_empty());
}

#[test]
fn attack_move_keeps_its_stance_during_contact_and_finishes_afterwards() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    let b = w.spawn(1, CLASS_PIKEMAN, at(14, 10));
    w.step(&[
        Command::SearchEnemy {
            units: vec![b],
            on: false,
        },
        Command::Move {
            units: vec![a],
            goal: at(20, 10),
            attack: true,
            dir: east(),
        },
    ]);
    for _ in 0..20 {
        w.step(&[]);
        if w.unit(a).unwrap().chase.is_some() {
            break;
        }
    }
    let u = w.unit(a).unwrap();
    assert_eq!(u.chase, Some(Target::Unit(b)));
    assert!(u.weapon_ready);
    assert!(matches!(
        u.order,
        Order::Move {
            attack: true,
            arrived: false,
            ..
        }
    ));
    w.kill(b);
    for _ in 0..300 {
        w.step(&[]);
        if !w.unit(a).unwrap().weapon_ready {
            break;
        }
    }
    let u = w.unit(a).unwrap();
    assert!(matches!(
        u.order,
        Order::Move {
            attack: false,
            arrived: true,
            ..
        }
    ));
    assert!(!u.weapon_ready);
    assert_eq!(u.chase, None);
}

#[test]
fn shift_move_during_attack_move_keeps_the_current_contact() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    let b = w.spawn(1, CLASS_PIKEMAN, at(14, 10));
    w.step(&[
        Command::SearchEnemy {
            units: vec![b],
            on: false,
        },
        Command::Move {
            units: vec![a],
            goal: at(20, 10),
            attack: true,
            dir: east(),
        },
    ]);
    for _ in 0..20 {
        if w.unit(a).unwrap().chase.is_some() {
            break;
        }
        w.step(&[]);
    }
    assert_eq!(w.unit(a).unwrap().chase, Some(Target::Unit(b)));
    w.units[a.index as usize].search_timer = 5;
    w.step(&[Command::Enqueue {
        units: vec![a],
        order: OrderRequest::Move {
            goal: at(20, 30),
            attack: false,
            dir: south(),
        },
    }]);
    let u = w.unit(a).unwrap();
    assert!(matches!(u.order, Order::Move { attack: true, .. }));
    assert_eq!(u.chase, Some(Target::Unit(b)));
    assert!(u.weapon_ready);
    assert!(matches!(
        orders::slot(u, 1),
        Order::Move { attack: false, .. }
    ));
}

#[test]
fn missing_attack_target_cancels_action_and_starts_the_queued_attack() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    w.units[a.index as usize].facing = east();
    let b = w.spawn(
        1,
        CLASS_PIKEMAN,
        at(10, 10) + V2::new(ratio(7, 10), Fx::ZERO),
    );
    let c = w.spawn(1, CLASS_PIKEMAN, at(40, 40));
    w.step(&[
        Command::SearchEnemy {
            units: vec![b, c],
            on: false,
        },
        Command::Attack {
            units: vec![a],
            target: Target::Unit(b),
        },
        Command::Enqueue {
            units: vec![a],
            order: OrderRequest::Attack {
                target: Target::Unit(c),
            },
        },
    ]);
    for _ in 0..30 {
        if w.unit(a).unwrap().attack_state.is_some() {
            break;
        }
        w.step(&[]);
    }
    let u = w.unit(a).unwrap();
    assert!(u.attack_state.is_some() && u.clip_ticks > 1);
    let cooldown = u.cooldown;
    // World::kill убирает объект сразу. Диспетчер обнаруживает невалидный
    // приказ (miscext.script:306–315), без обработки FixArgLists смерти в бою.
    w.kill(b);
    w.step(&[]);
    let u = w.unit(a).unwrap();
    assert!(matches!(u.order, Order::Attack { target: Target::Unit(t), lock: true } if t == c));
    assert!(u.queue.is_empty());
    assert_eq!(u.attack_state, None);
    assert_eq!(u.clip_ticks, 0);
    assert_eq!(u.cooldown, cooldown.saturating_sub(1));
    assert!(u.weapon_ready);
    w.step(&[]);
    assert_eq!(w.unit(a).unwrap().chase, Some(Target::Unit(c)));
}

#[test]
fn active_attack_replacement_and_shift_then_death_use_the_correct_target() {
    for shift in [false, true] {
        let mut w = world();
        let a = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
        let b = w.spawn(
            1,
            CLASS_PIKEMAN,
            at(10, 10) + V2::new(ratio(7, 10), Fx::ZERO),
        );
        let c = w.spawn(1, CLASS_PIKEMAN, at(40, 40));
        // Начать реальный замах, прежде чем заменить/добавить приказ.
        w.step(&[
            Command::SearchEnemy {
                units: vec![b, c],
                on: false,
            },
            Command::Attack {
                units: vec![a],
                target: Target::Unit(b),
            },
        ]);
        for _ in 0..30 {
            if w.unit(a).unwrap().attack_state.is_some() {
                break;
            }
            w.step(&[]);
        }
        let u = w.unit(a).unwrap();
        assert!(u.attack_state.is_some() && u.clip_ticks > 1);
        let seq = u.strike_seq;
        let hp = w.unit(b).unwrap().hp;
        if shift {
            w.step(&[
                Command::Enqueue {
                    units: vec![a],
                    order: OrderRequest::Attack {
                        target: Target::Unit(b),
                    },
                },
                Command::Enqueue {
                    units: vec![a],
                    order: OrderRequest::Attack {
                        target: Target::Unit(c),
                    },
                },
            ]);
            assert_eq!(w.unit(a).unwrap().chase, Some(Target::Unit(b)));
            assert_eq!(orders::len(w.unit(a).unwrap()), 3);
            // Штатная фаза смерти вызывает _misc_FixArgLists; обе ссылки
            // на погибшего должны исчезнуть, дальний c останется в очереди.
            w.set_hp(Target::Unit(b), 0);
            w.step(&[]);
            assert!(w.unit(b).is_none());
            w.step(&[]);
        } else {
            w.step(&[Command::Attack {
                units: vec![a],
                target: Target::Unit(c),
            }]);
            assert_eq!(w.unit(b).unwrap().hp, hp);
        }
        let u = w.unit(a).unwrap();
        assert!(matches!(u.order, Order::Attack { target: Target::Unit(t), lock: true } if t == c));
        assert_eq!(u.chase, Some(Target::Unit(c)));
        assert!(u.queue.is_empty());
        assert_eq!(u.strike_seq, seq);
        assert_eq!(w.unit(c).unwrap().hp, 90);
    }
}

#[test]
fn replacing_attack_in_melee_range_discards_the_old_windup() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    w.units[a.index as usize].facing = east();
    let b = w.spawn(
        1,
        CLASS_PIKEMAN,
        at(10, 10) + V2::new(ratio(7, 10), Fx::ZERO),
    );
    let c = w.spawn(1, CLASS_PIKEMAN, at(40, 40));
    w.step(&[
        Command::SearchEnemy {
            units: vec![b, c],
            on: false,
        },
        Command::Attack {
            units: vec![a],
            target: Target::Unit(b),
        },
    ]);
    for _ in 0..30 {
        if w.unit(a).unwrap().attack_state.is_some() {
            break;
        }
        w.step(&[]);
    }
    let u = w.unit(a).unwrap();
    assert!(u.clip_ticks > 1 && !u.clip_after_strike);
    assert_eq!(u.strike_seq, 0);
    let attacker_pos = u.pos;
    let hp = w.unit(b).unwrap().hp;
    // Обе цели поочерёдно стоят в уже достигнутой точке контакта.
    // Движение и доворот не могут скрыть перенос старого клипа.
    let contact = w.unit(b).unwrap().pos;
    w.units[b.index as usize].pos = w.unit(c).unwrap().pos;
    w.units[c.index as usize].pos = contact;
    w.step(&[Command::Attack {
        units: vec![a],
        target: Target::Unit(c),
    }]);
    let u = w.unit(a).unwrap();
    assert_eq!(u.pos, attacker_pos);
    assert!(!u.walking);
    assert_eq!(u.chase, Some(Target::Unit(c)));
    assert_eq!(w.unit(b).unwrap().hp, hp);
    // Тег weapon_0 остался, а записи attack0 From idle0 нет (N-K31).
    // Новый вход сразу достигает петли удара, а не ждёт старый prepare0.
    assert_eq!(u.strike_seq, 1);
    assert!(u.clip_after_strike);
    assert_eq!(u.clip_ticks, u.cooldown);
    assert!(w.unit(c).unwrap().hp < hp);
}

/// Приказ атаки тоже поднимает оружие сразу — `weapontag := wtag` во всех
/// ветках `_unit_TryAttack` (`unit.script:8145`, `:8310`, `:8336`).
#[test]
fn attack_order_draws_the_weapon() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(10, 32));
    let b = w.spawn(1, CLASS_PIKEMAN, at(40, 32));
    assert!(!w.unit(a).unwrap().weapon_ready);
    w.step(&[Command::Attack {
        units: vec![a],
        target: Target::Unit(b),
    }]);
    assert!(w.unit(a).unwrap().weapon_ready);
}

/// Автозахват (юнит сам увидел врага) — тоже боевая стойка: до контакта
/// далеко, а оружие уже в руках (`unit.script:8145`).
#[test]
fn auto_acquired_target_draws_the_weapon() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(30, 32));
    let _b = w.spawn(1, CLASS_PIKEMAN, at(36, 32));
    for _ in 0..9 {
        w.step(&[]);
    }
    assert!(w.unit(a).unwrap().chase.is_some());
    assert!(w.unit(a).unwrap().weapon_ready);
}

// ---- инвариант очереди ---------------------------------------------------

/// Инвариант «`order == Idle` ⇒ очередь пуста» держится через весь бой:
/// иначе очередь молча замерла бы, а `orders::len` начал бы врать.
#[test]
fn queue_invariant_holds_through_a_battle() {
    let mut w = World::new(7, Map::open(48, 48), scenario::m1_classes());
    let mut side = |owner: u8, x0: i64| -> Vec<UnitId> {
        (0..12)
            .map(|k| w.spawn(owner, CLASS_PIKEMAN, at(x0 + k % 4, 20 + k / 4)))
            .collect()
    };
    let a = side(0, 8);
    let b = side(1, 34);
    w.step(&[
        Command::Move {
            units: a,
            goal: at(34, 22),
            attack: true,
            dir: V2::ZERO,
        },
        Command::Move {
            units: b,
            goal: at(8, 22),
            attack: true,
            dir: V2::ZERO,
        },
    ]);
    for _ in 0..400 {
        w.step(&[]);
        for u in w.units.iter().filter(|u| u.alive) {
            assert!(
                !matches!(u.order, Order::Idle) || u.queue.is_empty(),
                "у юнита без приказа не может быть непустой очереди"
            );
            assert!(u.queue.len() < MAX_ORDERS, "очередь не длиннее 12 слотов");
        }
    }
}

/// Пустой класс без оружия приказа атаки не получает вовсе
/// (`_unit_CanKill`, `unit.script:7332`): барабанщик по врагу не пойдёт.
#[test]
fn unarmed_unit_never_gets_an_attack_order() {
    let mut w = world();
    let d = w.spawn(0, scenario::CLASS_DRUMMER, at(10, 10));
    let b = w.spawn(1, CLASS_PIKEMAN, at(12, 10));
    assert!(
        w.classes[scenario::CLASS_DRUMMER as usize].weapon.is_none(),
        "барабанщик безоружен"
    );
    w.step(&[Command::Attack {
        units: vec![d],
        target: Target::Unit(b),
    }]);
    assert!(matches!(w.unit(d).unwrap().order, Order::Idle));
}

/// Класс без оружия вообще: тест выше опирается на `kmask`, а не на наличие
/// ствола, — фиксируем, что именно `kmask` и решает.
#[test]
fn can_kill_gate_is_the_kmask() {
    let mut classes = scenario::m1_classes();
    let mut blind: UnitClass = classes[CLASS_PIKEMAN as usize].clone();
    blind.sid = "blind".into();
    blind.kmask = 0;
    blind.weapon = Some(WeaponClass {
        ..classes[CLASS_PIKEMAN as usize].weapon.clone().unwrap()
    });
    classes.push(blind);
    let blind_class = (classes.len() - 1) as u16;
    let mut w = World::new(1, Map::open(32, 32), classes);
    let a = w.spawn(0, blind_class, at(10, 10));
    let b = w.spawn(1, CLASS_PIKEMAN, at(12, 10));
    w.step(&[Command::Attack {
        units: vec![a],
        target: Target::Unit(b),
    }]);
    assert!(matches!(w.unit(a).unwrap().order, Order::Idle));
}

// ---- sim.move-idir: фронт в приказе и сетка сборной группы (задача П25) ---

fn dir_of(w: &World, id: UnitId) -> V2 {
    match w.unit(id).unwrap().order {
        Order::Move { dir, .. } => dir,
        other => panic!("ожидался Move, получено {other:?}"),
    }
}

/// Явный `dir` приказа (протяжка ПКМ, `_player_SetGroupPosition(..., dirX,
/// dirZ, ...)`, onmousedown.inc:858) СИЛЬНЕЕ направления марша: группа идёт
/// на восток, а фронт получает южный.
#[test]
fn explicit_dir_beats_the_march_direction() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    let b = w.spawn(0, CLASS_PIKEMAN, at(10, 11));
    w.step(&[Command::Move {
        units: vec![a, b],
        goal: at(40, 10),
        attack: false,
        dir: south(),
    }]);
    assert_eq!(dir_of(&w, a), south());
    assert_eq!(dir_of(&w, b), south());
    // Фронт на юг ⇒ сетка уходит НА СЕВЕР от точки приказа: обе шеренги
    // (двое дают cols = 2, rows = 1) стоят на полшага выше по y.
    for id in [a, b] {
        assert_eq!(
            goal_of(&w, id, 0).unwrap().y,
            Fx::from_num(10) - HALF_CELL,
            "строй обязан стоять ЗА точкой приказа против dir"
        );
    }
}

/// Нулевой `dir` = «жеста не было»: фронт считается как
/// `normalize(точка − центр группы)` (ai.script:642-643).
#[test]
fn zero_dir_means_the_march_direction() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    let b = w.spawn(0, CLASS_PIKEMAN, at(10, 12));
    // Центр (10, 11), цель (10, 40) ⇒ фронт строго на юг.
    w.step(&[Command::Move {
        units: vec![a, b],
        goal: at(10, 40),
        attack: false,
        dir: V2::ZERO,
    }]);
    assert_eq!(dir_of(&w, a), south());
    assert_eq!(dir_of(&w, b), south());
}

/// Вырожденный приказ (точка = центр группы) без жеста: у сборной группы, в
/// отличие от отряда, «текущего фронта» нет, поэтому берётся запасной `(1, 0)`
/// оригинала (ai.script:646-647).
#[test]
fn degenerate_order_without_dir_falls_back_to_plus_x() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    let b = w.spawn(0, CLASS_PIKEMAN, at(10, 12));
    w.step(&[Command::Move {
        units: vec![a, b],
        goal: at(10, 11),
        attack: false,
        dir: V2::ZERO,
    }]);
    assert_eq!(dir_of(&w, a), east());
}

/// Раздача клеток сборной группе целиком: размеры сетки, геометрия клетки и
/// ПОРЯДОК (кто впереди — тот в первой шеренге, `_squad_FullRebuildGrid`,
/// squad.script:229-249).
///
/// Девять пикинёров стоят квадратом 3×3, фронт задан на восток. Сетка —
/// 5×2 (`_group_CalcColsRows`), шаг 0.75 тайла, точка приказа = передняя
/// кромка. Проекция на `−dir` у целой колонки исходного квадрата одинакова,
/// поэтому весь тест держится на ничьих, а их разрешает НЕУСТОЙЧИВАЯ двоичная
/// вставка скрипта (`_misc_SortListByTagFloat`, misc.script:1869 — сравнение
/// строгое, серия равных переворачивается).
///
/// Общий список после первой сортировки — `[8,5,2,7,4,1,6,3,0]`: восточная
/// колонка (2,5,8) в обратном порядке, затем два юнита средней (7,4) — они и
/// составляют переднюю шеренгу из пяти клеток. Внутри шеренги вторая
/// сортировка (по `hdir`) переворачивает свои ничьи и даёт `[7,8,4,5,2]`;
/// вторая шеренга `[1,6,3,0]` → `[6,3,0,1]`.
#[test]
fn loose_group_cells_are_dealt_front_first() {
    let mut w = world();
    let mut ids = Vec::new();
    for k in 0..9i64 {
        let (col, row) = (k % 3, k / 3);
        ids.push(w.spawn(
            0,
            CLASS_PIKEMAN,
            V2::new(ratio(11 + 2 * col, 2), ratio(41 + 2 * row, 2)),
        ));
    }
    // Точка приказа — (40.5, 21.5), фронт на восток.
    let goal = V2::new(ratio(81, 2), ratio(43, 2));
    w.step(&[Command::Move {
        units: ids.clone(),
        goal,
        attack: false,
        dir: east(),
    }]);
    // (шеренга, колонка) для юнита k — руками по правилу сортировки.
    let cells = [
        (1, 2), // k = 0
        (1, 3), // k = 1
        (0, 4), // k = 2
        (1, 1), // k = 3
        (0, 2), // k = 4
        (0, 3), // k = 5
        (1, 0), // k = 6
        (0, 0), // k = 7
        (0, 1), // k = 8
    ];
    for (k, (row, col)) in cells.iter().enumerate() {
        // x = 40.5 − (2·row+1)·0.375; y = 21.5 + 1.5 − 0.75·col.
        let want = V2::new(
            ratio(81, 2) - ratio(3 * (2 * row + 1), 8),
            ratio(23, 1) - ratio(3 * col, 4),
        );
        assert_eq!(
            goal_of(&w, ids[k], 0).unwrap(),
            want,
            "юнит {k} обязан встать в клетку (шеренга {row}, колонка {col})"
        );
    }
}

/// Клеток хватает всем: сетка сборной группы никогда не оставляет юнита без
/// слота (`cols·rows >= n`), поэтому приказ получают ВСЕ выделенные.
#[test]
fn every_unit_of_a_loose_group_gets_a_cell() {
    for n in [1usize, 2, 5, 7, 13, 23, 40] {
        let mut w = world();
        let ids: Vec<UnitId> = (0..n)
            .map(|k| {
                w.spawn(
                    0,
                    CLASS_PIKEMAN,
                    V2::new(ratio(10 + k as i64, 1), Fx::from_num(10)),
                )
            })
            .collect();
        w.step(&[Command::Move {
            units: ids.clone(),
            goal: at(40, 40),
            attack: false,
            dir: V2::ZERO,
        }]);
        let mut slots: Vec<V2> = ids.iter().map(|id| goal_of(&w, *id, 0).unwrap()).collect();
        assert_eq!(slots.len(), n, "n={n}: приказ обязан получить каждый");
        slots.sort_by_key(|v| (v.x, v.y));
        slots.dedup();
        assert_eq!(slots.len(), n, "n={n}: две клетки совпали");
    }
}

// ---- пакет N-K5: смерть цели, поиск у трупа, контратака ------------------
//
// Спеки: `docs/spec/orders.md` §4.3, `docs/spec/search-enemy.md` §7,
// разбор — `docs/design/nk5-orders-search.md`.

/// `_misc_FixArgLists` (`miscext.script:818-857`): смерть объекта снимает
/// приказы на него ИЗ ВСЕХ СЛОТОВ сразу, а не по одному по мере всплытия
/// очереди. Очередь `[атака B, атака B, идти]` после смерти B становится
/// `[идти]` в тот же тик.
#[test]
fn dead_target_is_scrubbed_from_every_slot_of_the_queue() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, at(10, 10));
    let b = w.spawn(1, CLASS_PIKEMAN, at(30, 10));
    w.step(&[Command::Attack {
        units: vec![a],
        target: Target::Unit(b),
    }]);
    w.step(&[Command::Enqueue {
        units: vec![a],
        order: OrderRequest::Attack {
            target: Target::Unit(b),
        },
    }]);
    w.step(&[Command::Enqueue {
        units: vec![a],
        order: OrderRequest::Move {
            goal: at(10, 20),
            attack: false,
            dir: south(),
        },
    }]);
    assert_eq!(
        orders::len(w.unit(a).unwrap()),
        3,
        "два приказа атаки и Move"
    );

    // Убивает НЕ наш юнит: цель просто перестаёт жить в фазе смертей.
    w.set_hp(sim::world::Target::Unit(b), 0);
    w.step(&[]);
    assert_eq!(
        orders::len(w.unit(a).unwrap()),
        1,
        "оба приказа на покойника сняты одним махом"
    );
    assert!(matches!(
        orders::slot(w.unit(a).unwrap(), 0),
        Order::Move { .. }
    ));
}

/// `search-enemy.md` §13 п. 8: новая цель ищется ВОКРУГ ТРУПА, а не вокруг
/// себя, и радиус зависит от того, чей был приказ:
/// `gc_unit_searchvictimattargetdist = 6` тайлов у lock-цели
/// (`miscext.script:849`) и `4 − 0.25 = 3.75` у автозахваченной (`:851`).
///
/// Мушкетёр стоит в 20 тайлах от цели; рядом с трупом (в 5 тайлах от него,
/// в 25 от мушкетёра) — второй враг. Приказ игрока (lock) обязан перекинуть
/// мушкетёра на соседа трупа.
#[test]
fn corpse_retarget_searches_around_the_corpse() {
    let mut w = world();
    ammo(&mut w);
    let m = w.spawn(0, CLASS_MUSKETEER, at(10, 10));
    let victim = w.spawn(1, CLASS_PIKEMAN, at(30, 10));
    let neighbour = w.spawn(1, CLASS_PIKEMAN, at(35, 10)); // 5 тайлов от трупа
    w.step(&[
        // Врагам запрещено отвечать: тест про приказ мушкетёра.
        Command::SearchEnemy {
            units: vec![victim, neighbour],
            on: false,
        },
        Command::Attack {
            units: vec![m],
            target: Target::Unit(victim),
        },
    ]);
    assert!(matches!(
        orders::slot(w.unit(m).unwrap(), 0),
        Order::Attack { lock: true, .. }
    ));
    w.set_hp(sim::world::Target::Unit(victim), 0);
    w.step(&[]);
    assert_eq!(
        orders::slot(w.unit(m).unwrap(), 0),
        Order::Attack {
            target: Target::Unit(neighbour),
            lock: false,
        },
        "приказ у трупа: сосед в 5 тайлах от него, но в 25 от стрелка"
    );
}

/// Тот же расклад, но цель была АВТОЗАХВАЧЕНА (`lock = false`): радиус поиска
/// у трупа 3.75 тайла (`miscext.script:851`), сосед в 5 тайлах в него не
/// попадает — новый приказ не появляется.
#[test]
fn corpse_retarget_radius_is_smaller_for_an_auto_target() {
    let mut w = world();
    ammo(&mut w);
    let m = w.spawn(0, CLASS_MUSKETEER, at(10, 10));
    let victim = w.spawn(1, CLASS_PIKEMAN, at(20, 10)); // в detect мушкетёра (15)? нет — ставим ближе
    let neighbour = w.spawn(1, CLASS_PIKEMAN, at(25, 10)); // 5 тайлов от трупа
    w.step(&[Command::SearchEnemy {
        units: vec![victim, neighbour],
        on: false,
    }]);
    // Автозахват: приказ ставит сам юнит, `progress = default`
    // (`unit.script:7340`). Эмулируем его тем же вариантом приказа.
    w.units[m.index as usize].order = Order::Attack {
        target: Target::Unit(victim),
        lock: false,
    };
    w.set_hp(sim::world::Target::Unit(victim), 0);
    w.step(&[]);
    assert!(
        !matches!(
            orders::slot(w.unit(m).unwrap(), 0),
            Order::Attack {
                target: Target::Unit(id),
                ..
            } if id == neighbour
        ),
        "3.75 тайла вокруг трупа соседа в 5 тайлах не достают"
    );
}

/// Парный положительный к предыдущему: сосед в 3 тайлах от трупа в радиус
/// автозахвата (3.75, `miscext.script:851`) попадает — приказ появляется.
/// Оба теста вместе фиксируют именно ГРАНИЦУ радиуса, а не «поиска нет».
#[test]
fn corpse_retarget_takes_a_neighbour_inside_the_auto_radius() {
    let mut w = world();
    ammo(&mut w);
    let m = w.spawn(0, CLASS_MUSKETEER, at(10, 10));
    let victim = w.spawn(1, CLASS_PIKEMAN, at(20, 10));
    let neighbour = w.spawn(1, CLASS_PIKEMAN, at(23, 10)); // 3 тайла от трупа
    w.step(&[Command::SearchEnemy {
        units: vec![victim, neighbour],
        on: false,
    }]);
    w.units[m.index as usize].order = Order::Attack {
        target: Target::Unit(victim),
        lock: false,
    };
    w.set_hp(sim::world::Target::Unit(victim), 0);
    w.step(&[]);
    assert_eq!(
        orders::slot(w.unit(m).unwrap(), 0),
        Order::Attack {
            target: Target::Unit(neighbour),
            lock: false,
        },
        "3 тайла < 3.75 — сосед трупа становится новой целью"
    );
}

/// `search-enemy.md` §13 п. 7: контратака различает ПУЛЮ и САБЛЮ.
/// `bCanHeadShot := weapkind ∈ {arrow, bullet}` (`miscext2.script:334`), а
/// третья альтернатива гейта (`:484`) открыта только для НЕ пулевого урона —
/// поэтому занятый ресурсом отвечает на удар саблей.
#[test]
fn a_gatherer_answers_a_sabre() {
    let (mut w, p, _foe) = gatherer_under_attack(CLASS_PIKEMAN);
    for _ in 0..12 {
        w.step(&[]);
    }
    assert!(
        matches!(orders::slot(w.unit(p).unwrap(), 0), Order::Attack { .. }),
        "рукопашный удар поднимает крестьянина от работы"
    );
    assert!(
        matches!(orders::slot(w.unit(p).unwrap(), 1), Order::Gather { .. }),
        "приказ добычи уехал в слот 1: контратака ставится bDoFirst=True"
    );
}

/// Тот же крестьянин под ВЫСТРЕЛОМ (`kind = bullet`) не отвечает и не
/// бросает работу (`miscext2.script:484`).
#[test]
fn a_gatherer_ignores_a_bullet() {
    let (mut w, p, _foe) = gatherer_under_attack(CLASS_MUSKETEER);
    for _ in 0..12 {
        w.step(&[]);
    }
    assert!(
        matches!(orders::slot(w.unit(p).unwrap(), 0), Order::Gather { .. }),
        "выстрел от работы не отрывает"
    );
    assert!(
        w.unit(p).unwrap().chase.is_none(),
        "и цели у добытчика не появляется"
    );
}

/// Крестьянин (в M1-наборе это пикинёр) рубит дерево, рядом — враг класса
/// `foe_class`, которому разрешено бить.
fn gatherer_under_attack(foe_class: u16) -> (World, UnitId, UnitId) {
    let mut w = world();
    ammo(&mut w);
    let node = w.spawn_resource_node(sim::economy::RES_WOOD, at(20, 20), 1000);
    let p = w.spawn(0, CLASS_PIKEMAN, at(20, 20));
    // Мушкетёру нужна дистанция в его окне (7.5…15 тайлов), пикинёру — вплотную.
    let foe_pos = if foe_class == CLASS_MUSKETEER {
        at(30, 20)
    } else {
        V2::new(ratio(205, 10), Fx::from_num(20))
    };
    let foe = w.spawn(1, foe_class, foe_pos);
    w.step(&[Command::Gather {
        units: vec![p],
        node,
    }]);
    (w, p, foe)
}

/// Период самопоиска — `uniqrnd·0.15 + 0.3` с (`units/unit.inc/nothing.inc:176`),
/// то есть 6/8/10 наших тиков (`search-enemy.md` §13 п. 12). Проверяем
/// наблюдаемо: враг, появившийся сразу после чужого «окна поиска», берётся в
/// цель не в тот же тик, а на следующем окне.
#[test]
fn self_search_runs_once_per_period_not_every_tick() {
    let mut w = world();
    ammo(&mut w);
    let m = w.spawn(0, CLASS_MUSKETEER, at(10, 10));
    w.step(&[]); // первое окно поиска — врагов нет
    let foe = w.spawn(1, CLASS_PIKEMAN, at(15, 10));
    w.step(&[Command::SearchEnemy {
        units: vec![foe],
        on: false,
    }]);
    assert!(
        w.unit(m).unwrap().chase.is_none(),
        "поиск не идёт каждый тик — окно уже израсходовано"
    );
    let mut delay = 1;
    while w.unit(m).unwrap().chase.is_none() {
        w.step(&[]);
        delay += 1;
        assert!(delay <= 10, "период не может быть длиннее 10 тиков");
    }
    assert!(
        (2..=10).contains(&delay),
        "цель взята на {delay}-м тике — период 6/8/10"
    );
}

/// Боеприпасы обоим игрокам: мушкетёр платит за выстрел железом и углём.
fn ammo(w: &mut World) {
    for p in 0..2u8 {
        w.set_resources(p, [10_000; sim::NUM_RESOURCES]);
    }
}
