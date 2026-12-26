//! Охрана как ПРИКАЗ С ЦЕЛЬЮ — `gc_obj_order_type_guard = 18`
//! (`dmscript.global:648`), кирпич N-K19.
//!
//! Спека — `docs/spec/revision-lib-vs-sim.md` §6 (находка 3 ревизии N-R1),
//! разбор и расхождения — `docs/design/nk19-guard-order.md`. Планка сверки —
//! **data**: каждое число со ссылкой `файл:строка` на скрипты оригинала.
//!
//! Дистанционные ветки сопровождения по чистой геометрии пиннятся юнит-тестами
//! внутри `crates/sim/src/guard.rs`; здесь — раздача приказа, гейты, сквозное
//! сопровождение в мире и влияние охраны на бой рукопашника.

use sim::building::Footprint;
use sim::class::UnitClass;
use sim::guard::MAX_GUARDS;
use sim::{BuildingClass, Command, Fx, Map, Order, OrderRequest, Target, UnitId, World, V2};

const PIKE: u16 = 0;
const MUSKETEER: u16 = 1;
/// Копия пикинёра с `objprop.bcapture` — «крестьянин» этого файла: гейт
/// `not bcapture` (`player.script:2422`) обязан его отсеять.
const CAPTURER: u16 = 6;

fn classes() -> Vec<UnitClass> {
    let mut cs = sim::scenario::m1_classes();
    let mut peasant = cs[0].clone();
    peasant.sid = "peaaus".into();
    peasant.bcapture = true;
    cs.push(peasant);
    cs
}

fn world() -> World {
    let mut w = World::new(5, Map::open(64, 64), classes()).with_building_classes(vec![
        BuildingClass::simple("hut", 1_000, Footprint::rect(1, 1)),
    ]);
    w.set_resources(0, [1_000_000; 6]);
    w.set_resources(1, [1_000_000; 6]);
    w
}

fn tc(x: i32, y: i32) -> V2 {
    Map::tile_center(x, y)
}

/// Точка в тайлах с дробной частью: `x` и `y` — восьмые доли тайла.
fn at(x: i64, y: i64) -> V2 {
    V2::new(Fx::from_num(x) / 8, Fx::from_num(y) / 8)
}

fn order_of(w: &World, id: UnitId) -> Order {
    w.unit(id).expect("юнит жив").order
}

fn is_guard(w: &World, id: UnitId) -> bool {
    matches!(order_of(w, id), Order::Guard { .. })
}

fn dist(w: &World, id: UnitId, p: V2) -> Fx {
    (w.unit(id).unwrap().pos - p).len()
}

// ---- Раздача приказа (`_player_OrderUnitsToGuard`) ----------------------

/// Лимит `gc_MaxGuardOrderCount = 2` (`dmscript.global:158`, проверка
/// `ind >= gc_MaxGuardOrderCount → break`, `player.script:2430-2431`): из
/// четырёх выделенных приказ получают ДВА БЛИЖАЙШИХ к цели, остальные
/// остаются без приказа.
#[test]
fn only_two_nearest_get_the_order() {
    let mut w = world();
    let trg = w.spawn(0, PIKE, tc(10, 10));
    // Порядок в списке нарочно НЕ совпадает с порядком по дистанции —
    // выбирает сортировка, а не позиция в выделении.
    let far = w.spawn(0, PIKE, tc(20, 10));
    let near = w.spawn(0, PIKE, tc(12, 10));
    let mid = w.spawn(0, PIKE, tc(14, 10));
    let farthest = w.spawn(0, PIKE, tc(30, 10));
    w.step(&[Command::Guard {
        units: vec![far, near, mid, farthest],
        target: Target::Unit(trg),
    }]);
    assert_eq!(MAX_GUARDS, 2, "gc_MaxGuardOrderCount = 2");
    assert!(is_guard(&w, near), "ближайший охраняет");
    assert!(is_guard(&w, mid), "второй по близости охраняет");
    assert!(!is_guard(&w, far), "третий по близости приказа не получает");
    assert!(!is_guard(&w, farthest), "четвёртый — тем более");
}

/// Ничьи по дистанции разрешает дословная `_misc_SortListByTagFloat`
/// (`misc.script:1825-1884`) — она НЕ устойчива и серию равных
/// ПЕРЕВОРАЧИВАЕТ, поэтому из трёх равноудалённых приказ достаётся двум
/// ПОСЛЕДНИМ в списке, в обратном порядке.
#[test]
fn ties_are_resolved_by_reversed_list_order() {
    let mut w = world();
    let trg = w.spawn(0, PIKE, tc(10, 10));
    let a = w.spawn(0, PIKE, tc(10, 5));
    let b = w.spawn(0, PIKE, tc(5, 10));
    let c = w.spawn(0, PIKE, tc(15, 10));
    w.step(&[Command::Guard {
        units: vec![a, b, c],
        target: Target::Unit(trg),
    }]);
    assert!(
        is_guard(&w, c) && is_guard(&w, b),
        "выигрывают двое последних"
    );
    assert!(!is_guard(&w, a), "первый в списке при ничьей проигрывает");
}

/// Гейт `not bcapture` (`player.script:2422`): крестьянин охранять не умеет —
/// и, что важнее, НЕ занимает один из двух слотов, приказ уходит следующим.
#[test]
fn capturer_never_guards_and_does_not_take_a_slot() {
    let mut w = world();
    let trg = w.spawn(0, PIKE, tc(10, 10));
    let peasant = w.spawn(0, CAPTURER, tc(11, 10)); // самый близкий
    let p1 = w.spawn(0, PIKE, tc(13, 10));
    let p2 = w.spawn(0, PIKE, tc(15, 10));
    w.step(&[Command::Guard {
        units: vec![peasant, p1, p2],
        target: Target::Unit(trg),
    }]);
    assert!(!is_guard(&w, peasant), "bcapture охранять не может");
    assert!(
        is_guard(&w, p1) && is_guard(&w, p2),
        "оба слота ушли солдатам"
    );
}

/// Гейт ЦЕЛИ (`(myplmask and enemyplmask(цели)) = 0`, `onmousedown.inc:398`):
/// по врагу режим охраны не срабатывает вовсе.
#[test]
fn enemy_target_is_rejected() {
    let mut w = world();
    let enemy = w.spawn(1, PIKE, tc(10, 10));
    let p = w.spawn(0, PIKE, tc(12, 10));
    w.step(&[Command::Guard {
        units: vec![p],
        target: Target::Unit(enemy),
    }]);
    assert!(!is_guard(&w, p), "врага охранять нельзя");
}

/// Приказ насильно снимает «держать позицию» (`bstandground := False`,
/// `player.script:2424`) и НЕ трогает «атаковать»: строки `bsearchenemy :=
/// True` в `_player_OrderUnitsToGuard` нет (сравните с `:2459` у обстрела
/// точки).
#[test]
fn guard_drops_hold_and_keeps_search_enemy_flag() {
    let mut w = world();
    let trg = w.spawn(0, PIKE, tc(10, 10));
    let p = w.spawn(0, PIKE, tc(12, 10));
    w.step(&[Command::StandGround {
        units: vec![p],
        on: true,
    }]);
    w.step(&[Command::SearchEnemy {
        units: vec![p],
        on: false,
    }]);
    w.step(&[Command::Guard {
        units: vec![p],
        target: Target::Unit(trg),
    }]);
    let u = w.unit(p).unwrap();
    assert!(is_guard(&w, p));
    assert!(!u.stand_ground, "охрана снимает hold (player.script:2424)");
    assert!(
        !u.search_enemy,
        "флаг «атаковать» охрана не включает — этой строки в оригинале нет"
    );
}

/// Shift (`bClearOrders := not Shift`, `onmousedown.inc:400`) кладёт охрану в
/// ХВОСТ очереди (`bDoFirst = False`, `unit.script:5611`), не снося текущий
/// приказ; без Shift — сносит.
#[test]
fn shift_appends_guard_to_the_queue() {
    let mut w = world();
    let trg = w.spawn(0, PIKE, tc(10, 10));
    let p = w.spawn(0, PIKE, tc(12, 10));
    w.step(&[Command::Move {
        units: vec![p],
        goal: tc(30, 30),
        attack: false,
        dir: V2::ZERO,
    }]);
    w.step(&[Command::Enqueue {
        units: vec![p],
        order: OrderRequest::Guard {
            target: Target::Unit(trg),
        },
    }]);
    let u = w.unit(p).unwrap();
    assert!(matches!(u.order, Order::Move { .. }), "текущий приказ цел");
    assert!(
        matches!(u.queue.first(), Some(Order::Guard { .. })),
        "охрана дописана в хвост"
    );
    // А без Shift тот же приказ очередь сносит.
    w.step(&[Command::Guard {
        units: vec![p],
        target: Target::Unit(trg),
    }]);
    let u = w.unit(p).unwrap();
    assert!(is_guard(&w, p));
    assert!(u.queue.is_empty(), "bClearOrders = True сносит очередь");
}

/// `_unit_IsGuard` (`unit.script:3491-3508`) смотрит ВСЮ занятую голову
/// очереди, а не только текущий приказ (кирпич N-K69).
///
/// Сцена — та же «отложенная охрана», что в `shift_appends_guard_to_the_queue`:
/// марш плюс Shift+G. До кирпича ядро отдавало наружу только `order`, и такой
/// юнит читался как «не охраняет» — ступень фильтра выделения его теряла.
#[test]
fn a_queued_guard_still_counts_as_guarding() {
    let mut w = world();
    let trg = w.spawn(0, PIKE, tc(10, 10));
    let p = w.spawn(0, PIKE, tc(12, 10));
    // Просто марш — не охрана.
    w.step(&[Command::Move {
        units: vec![p],
        goal: tc(30, 30),
        attack: false,
        dir: V2::ZERO,
    }]);
    assert!(!w.unit(p).unwrap().is_guard(), "марш охраной не считается");
    // Shift+G поверх марша: текущий приказ прежний, охрана в хвосте.
    w.step(&[Command::Enqueue {
        units: vec![p],
        order: OrderRequest::Guard {
            target: Target::Unit(trg),
        },
    }]);
    let u = w.unit(p).unwrap();
    assert!(
        matches!(u.order, Order::Move { .. }),
        "текущий приказ — марш"
    );
    assert!(u.is_guard(), "но охрана уже стои́т в очереди");
    // Охрана текущим приказом — тоже да.
    w.step(&[Command::Guard {
        units: vec![p],
        target: Target::Unit(trg),
    }]);
    assert!(w.unit(p).unwrap().is_guard());
    // Без приказов — нет: `orders[0] = none` даёт немедленный выход
    // (`unit.script:3499-3500`).
    w.step(&[Command::Stop { units: vec![p] }]);
    let u = w.unit(p).unwrap();
    assert!(matches!(u.order, Order::Idle), "приказ снят");
    assert!(!u.is_guard(), "пустая очередь — не охрана");
}

// ---- Сопровождение (`miscext.script:491-579`) ---------------------------

/// Цель-ЮНИТ: охранник трогается с `1.5` (`:552`) и встаёт в `0.5` от цели
/// (`_misc_VectorLerpDist(..., 0.5, ...)`, `:554-556`).
#[test]
fn escort_of_a_unit_stops_half_a_tile_away() {
    let mut w = world();
    let trg = w.spawn(0, PIKE, tc(10, 10));
    let p = w.spawn(0, PIKE, tc(16, 10));
    w.step(&[Command::Guard {
        units: vec![p],
        target: Target::Unit(trg),
    }]);
    for _ in 0..200 {
        w.step(&[]);
    }
    let tpos = w.unit(trg).unwrap().pos;
    let d = dist(&w, p, tpos);
    assert!(
        (d - Fx::ONE / 2).abs() < Fx::ONE / 64,
        "охранник встаёт ровно в 0.5 тайла от цели, а он в {d}"
    );
    assert!(
        matches!(order_of(&w, p), Order::Guard { moving: false, .. }),
        "дойдя до точки, охранник встаёт (move_idle)"
    );
}

/// Порога «подойти ближе» у цели-юнита нет: пока дистанция < 1.5, охранник не
/// делает НИЧЕГО (`:552`) — в том числе не подходит на свои 0.5.
#[test]
fn escort_of_a_unit_ignores_target_closer_than_1_5() {
    let mut w = world();
    let trg = w.spawn(0, PIKE, tc(10, 10));
    // 1.25 тайла — меньше порога 1.5.
    let p = w.spawn(0, PIKE, at(10 * 8 + 10, 10 * 8));
    let start = w.unit(p).unwrap().pos;
    w.step(&[Command::Guard {
        units: vec![p],
        target: Target::Unit(trg),
    }]);
    for _ in 0..20 {
        w.step(&[]);
    }
    assert_eq!(w.unit(p).unwrap().pos, start, "охранник стои́т на месте");
}

/// Цель ушла — охранник идёт следом (та же ветка `:552-571`, точка
/// пересчитывается по гистерезису `gc_objectEpsilonDist*2`).
#[test]
fn escort_follows_a_moving_target() {
    let mut w = world();
    let trg = w.spawn(0, PIKE, tc(10, 10));
    let p = w.spawn(0, PIKE, tc(11, 10));
    w.step(&[Command::Guard {
        units: vec![p],
        target: Target::Unit(trg),
    }]);
    w.step(&[Command::Move {
        units: vec![trg],
        goal: tc(25, 10),
        attack: false,
        dir: V2::ZERO,
    }]);
    for _ in 0..400 {
        w.step(&[]);
    }
    let tpos = w.unit(trg).unwrap().pos;
    assert!(
        dist(&w, p, tc(10, 10)) > Fx::from_num(5),
        "охранник ушёл со старого места"
    );
    assert!(
        dist(&w, p, tpos) < Fx::from_num(2),
        "и держится рядом с целью"
    );
}

/// Цель-ЗДАНИЕ: точка здания стои́т в коллизии, значит работает ветка
/// `mindst = 1`, `maxdst = 1.5` (`:508-509`), а дистанция считается до точки
/// ВЫХОДА из коллизии (`TraceLineQuadTreeExt`, `:513`), то есть до края
/// футпринта. Для здания 1×1 край — в полутайле от центра, поэтому охранник
/// встаёт ближе 1.5 тайла от центра и не ближе 1.
#[test]
fn escort_of_a_building_stops_near_its_edge() {
    let mut w = world();
    let b = w
        .place_building_forced(0, 0, tc(10, 10))
        .expect("здание встало");
    let bpos = w.building(b).unwrap().pos();
    let p = w.spawn(0, PIKE, tc(20, 10));
    w.step(&[Command::Guard {
        units: vec![p],
        target: Target::Building(b),
    }]);
    assert!(
        matches!(order_of(&w, p), Order::Guard { moving: true, .. }),
        "дальше maxdst = 1.5 охранник идёт к зданию"
    );
    for _ in 0..400 {
        w.step(&[]);
    }
    let d = dist(&w, p, bpos);
    assert!(
        d > Fx::ONE && d < Fx::from_num(2),
        "охранник здания встаёт в 1…1.5 тайла от КРАЯ (для 1×1 это ~1…2 от центра), а он в {d}"
    );
    assert!(
        matches!(order_of(&w, p), Order::Guard { moving: false, .. }),
        "подойдя ближе mindst, охранник встаёт"
    );
}

/// Смерть цели: `GetGameObjectPlayableObjectByHandle` ложно ⇒
/// `_unit_ClearOrders(hnd)` (`:493`, `:578`) — сносится ВЕСЬ приказной стек,
/// включая очередь, а не только текущий приказ.
#[test]
fn dead_target_clears_the_whole_order_stack() {
    let mut w = world();
    let trg = w.spawn(0, PIKE, tc(10, 10));
    let p = w.spawn(0, PIKE, tc(16, 10));
    w.step(&[Command::Guard {
        units: vec![p],
        target: Target::Unit(trg),
    }]);
    w.step(&[Command::Enqueue {
        units: vec![p],
        order: OrderRequest::Move {
            goal: tc(30, 30),
            attack: false,
            dir: V2::ZERO,
        },
    }]);
    assert!(is_guard(&w, p) && !w.unit(p).unwrap().queue.is_empty());
    w.kill(trg);
    w.step(&[]);
    let u = w.unit(p).unwrap();
    assert_eq!(u.order, Order::Idle, "приказ охраны снят целиком");
    assert!(u.queue.is_empty(), "очередь снесена вместе с ним");
}

/// Мёртвая цель на момент приказа: раздача не даёт приказа никому
/// (`GetGameObjectPositionXByHandle` мёртвого хэндла в оригинале не
/// существует; у нас `target_pos` = None).
#[test]
fn order_on_a_dead_target_does_nothing() {
    let mut w = world();
    let trg = w.spawn(0, PIKE, tc(10, 10));
    let p = w.spawn(0, PIKE, tc(12, 10));
    w.kill(trg);
    w.step(&[Command::Guard {
        units: vec![p],
        target: Target::Unit(trg),
    }]);
    assert!(!is_guard(&w, p));
}

// ---- Влияние охраны на бой рукопашника ---------------------------------

/// `searchdist := min(searchdist, gc_gameplay_meleeguardmaxsearchdist = 2.5)`
/// у рукопашника в охране (`unit.script:5473-5474`): враг в 3 тайлах, который
/// без приказа выбирается сразу (пика видит на 13.125), в охране НЕ
/// выбирается.
#[test]
fn melee_guard_search_is_capped_at_2_5() {
    let mut w = world();
    let p = w.spawn(0, PIKE, tc(10, 10));
    // Проверяем радиус в открытое окно поиска, иначе Guard с длинной
    // фазой рождения (N-K126) даёт пустую цель при любом расстоянии.
    w.units[p.index as usize].search_timer = 0;
    let trg = w.spawn(0, PIKE, at(10 * 8 + 2, 10 * 8));
    let _enemy = w.spawn(1, PIKE, tc(13, 10)); // 3 тайла > 2.5
    w.step(&[Command::Guard {
        units: vec![p],
        target: Target::Unit(trg),
    }]);
    assert!(is_guard(&w, p), "приказ выдан");
    assert!(
        w.unit(p).unwrap().chase.is_none(),
        "в охране рукопашник не видит врага дальше 2.5 тайла"
    );

    // Контроль: без приказа охраны тот же враг выбирается на первом же тике.
    let mut w = world();
    let p = w.spawn(0, PIKE, tc(10, 10));
    w.units[p.index as usize].search_timer = 0;
    let _enemy = w.spawn(1, PIKE, tc(13, 10));
    w.step(&[]);
    assert!(
        w.unit(p).unwrap().chase.is_some(),
        "контроль: вне охраны цель в 3 тайлах берётся"
    );
}

/// Предел ПОГОНИ рукопашника в охране — `2.5·1.5 = 3.75` тайла
/// (`unit.script:8085-8086`): уже выбранная цель, отскочившая дальше,
/// отпускается.
#[test]
fn melee_guard_chase_is_capped_at_3_75() {
    let mut w = world();
    let p = w.spawn(0, PIKE, tc(10, 10));
    // Открываем поиск на тике 0 независимо от фазы рождения (N-K126).
    w.units[p.index as usize].search_timer = 0;
    let trg = w.spawn(0, PIKE, at(10 * 8 + 2, 10 * 8));
    let enemy = w.spawn(1, PIKE, tc(12, 10)); // 2 тайла — в пределах 2.5
    w.step(&[Command::Guard {
        units: vec![p],
        target: Target::Unit(trg),
    }]);
    assert!(
        w.unit(p).unwrap().chase.is_some(),
        "цель под носом выбирается и в охране"
    );
    // Цель сместилась за предел погони и продолжает двигаться.
    // Для неподвижной цели действует исключение unit.script:8098–8100.
    let ei = enemy.index as usize;
    w.units[ei].pos = tc(15, 10);
    w.units[ei].walking = true;
    w.step(&[]);
    assert!(
        w.unit(p).unwrap().chase.is_none(),
        "дальше 3.75 тайла охранник цель отпускает"
    );
}

// ---- N-K123: снятие охраны — `_unit_ClearOrders`, а не `_unit_Stop` --------

/// Ветка `G` по охраняющему (`onshortcut.inc:362`) зовёт голый
/// `_unit_ClearOrders` (`unit.script:2870-2880`), в котором НЕТ
/// `_unit_SetSTO(…, 0)` — тот стоит только в `_unit_Stop` (`:4771`). Обе
/// половины: после `ClearOrders` стрелок в охране цель СОХРАНЯЕТ, после
/// `Stop` — теряет. Иначе направление условия не доказано.
#[test]
fn clear_orders_keeps_the_target_and_stop_drops_it() {
    let mut w = world();
    let guard = w.spawn(0, MUSKETEER, tc(10, 10));
    let ally = w.spawn(0, PIKE, at(10 * 8 + 2, 10 * 8));
    // 10 тайлов внутри окна мушкетёра 7.5..15 (unit.script:774).
    let enemy = w.spawn(1, PIKE, tc(20, 10));
    w.step(&[Command::Guard {
        units: vec![guard],
        target: Target::Unit(ally),
    }]);
    // При Guard фаза первого поиска может занять целую секунду (N-K126).
    for _ in 0..sim::TICK_RATE {
        if w.unit(guard).unwrap().chase.is_some() {
            break;
        }
        w.step(&[]);
    }
    assert!(is_guard(&w, guard), "приказ охраны выдан");
    let target = w.unit(guard).unwrap().chase;
    assert_eq!(target, Some(Target::Unit(enemy)));
    // Обе команды проверяем на одном тике без повторного поиска цели
    // (nothing.inc:176-177), иначе новый захват может скрыть сброс STO.
    assert!(w.unit(guard).unwrap().search_timer > 0);
    let mut stopped = w.clone();

    w.step(&[Command::ClearOrders { units: vec![guard] }]);
    assert!(!is_guard(&w, guard), "охрана снята");
    assert_eq!(
        w.unit(guard).unwrap().chase,
        target,
        "`_unit_ClearOrders` цель не трогает (unit.script:2870-2880)"
    );

    stopped.step(&[Command::Stop { units: vec![guard] }]);
    assert!(!is_guard(&stopped, guard), "охрана снята");
    assert!(
        stopped.unit(guard).unwrap().chase.is_none(),
        "`_unit_Stop` сбрасывает STO (unit.script:4771)"
    );
}
