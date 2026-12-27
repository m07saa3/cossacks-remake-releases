//! Десант — паром со сходнями (кирпич N-K81b, спека `docs/spec/naval.md` §6
//! и §8 п. 10; разбор — `docs/design/nk81b-naval.md`).
//!
//! Планка сверки — **data**: каждое число со ссылкой `файл:строка` (пути от
//! `data\scripts\` Steam-копии), допуск ноль.
//!
//! # Что это
//!
//! Единственный транспорт игры — `ferry`: `objprop.transport := 80+40`
//! (unit.script:2043) и `usage := gc_obj_usage_transport` (`:2045`) больше
//! не присваиваются нигде. Всё, что здесь, — про него:
//!
//! * **аппарель** (`ferry_ladder`): паром, пришедший по приказу в режиме
//!   `landing`, швартуется и через `gc_unit_opentraptime = 1.3` с ставит
//!   точку сбора на конце аппарели — `bRally` (`_unit_CheckTransportOpenTrap`,
//!   unit.script:11798-11819; состояние `SetRallyPoint`,
//!   `units/unit.inc/setrallypoint.inc`). Любой приказ движения аппарель
//!   поднимает ([`crate::orders`], miscext.script:325-336);
//! * **посадка** (`gototransport`): юнит идёт к концу аппарели, потом по ней
//!   внутрь и прячется в список `inside` (диспетчер, miscext.script:361-430);
//! * **выгрузка** (`exitunits`): по одному за `exitMaxDelay = 0.375` с, всегда
//!   элемент 0 списка (`_unit_TryExitUnits`, unit.script:12168-12190),
//!   коридором по аппарели наружу (`_unit_OrderLeave`, `:4427-4457`);
//! * **гибель**: пассажиры тонут вместе с носителем
//!   ([`crate::World::kill`], решение владельца 2026-09-04).
//!
//! # Чего здесь нет
//!
//! * клип `open`/`close` дочернего объекта, `RayCastIntersectEnabled`,
//!   `CIMovable` — картинка и мувер инерции (N-K127); наблюдаемая ядром часть
//!   швартовки — [`Unit::trap_timer`] и [`Unit::rally`].

use crate::class::UnitClass;
use crate::fx::{Fx, V2};
use crate::map::{Layer, Map, TAG_BUILDING, TAG_LANDBORDER, TAG_NONE, TAG_WATER, TAG_WATERBORDER};
use crate::mine::NO_CORRIDOR;
use crate::world::{Order, Unit, UnitId, World};

/// `gc_unit_opentraptime = 1.3` с (dmscript.global:195) — от швартовки до
/// `SetRallyPoint`, в тиках: `1.3 × 20 = 26` ровно. Клип `open` аппарели —
/// 40 кадров по 33 мс ≈ 1.32 с (`ferry_ladder.aaf`, кадры 40-79), то есть
/// точка сбора появляется, когда сходни легли.
pub const OPEN_TRAP_TICKS: u16 = 26;

/// Класс — транспорт (`objprop.transport > 0`).
fn is_transport(w: &World, i: usize) -> bool {
    w.classes[w.units[i].class as usize].is_transport()
}

/// Вместимость — `transport + individual.addtransport`
/// (unit.script:5567,10078, player.script:1257-1260). Улучшение
/// `ferry.1` добавляет 200 мест конкретному судну (country.script:3936).
pub fn capacity(w: &World, ferry: UnitId) -> i64 {
    w.unit(ferry).map_or(0, |u| {
        i64::from(w.classes[u.class as usize].transport) + i64::from(u.add_transport)
    })
}

/// `TObj.insidereserved` (unit.script:5576, снятие — `:2767-2782`) — как у
/// шахты ([`crate::mine::reserved`]), НЕ поле состояния: считается по ПРИКАЗАМ
/// посадки на этот паром у живых юнитов, по всем слотам очереди. Инкремент —
/// на каждый `_unit_OrderGoInside`, декремент — на уход приказа из ЛЮБОГО
/// слота, поэтому юнит с двумя такими приказами (Shift дважды) держит два
/// места, как в оригинале.
pub fn reserved(w: &World, ferry: UnitId) -> i64 {
    w.units
        .iter()
        .filter(|u| u.alive)
        .map(|u| {
            (0..crate::orders::len(u))
                .filter(|j| {
                    matches!(crate::orders::slot(u, *j), Order::GoTransport { target, .. } if target == ferry)
                })
                .count() as i64
        })
        .sum()
}

/// Занято мест: сидящие + идущие (player.script:1257).
pub fn occupied(w: &World, ferry: UnitId) -> i64 {
    w.unit(ferry)
        .map_or(0, |u| u.passengers.len() as i64 + reserved(w, ferry))
}

/// Конец аппарели в мире — `_unit_GetAbsLastExitPoint(ferry, rotate = true)`
/// (unit.script:4255-4270): последняя точка `ExitPoints` (`(5.5, 0)`,
/// objcustom.cfg:26634-26638), повёрнутая на курс корпуса. `None` — у класса
/// нет точек выхода.
pub fn ramp_end(w: &World, ferry: UnitId) -> Option<V2> {
    let u = w.unit(ferry)?;
    w.classes[u.class as usize].last_exit_point_abs(u.pos, u.facing)
}

/// `_misc_TestTransportExitPoint(x, z)` (misc.script:5512-5523): точка в
/// пределах карты и `GetMapCollisionTag(x, z, bBuildings = true) = 0` —
/// свободная суша без построек, воды и кромок.
pub fn test_exit_point(map: &Map, p: V2) -> bool {
    if p.x < Fx::ZERO
        || p.y < Fx::ZERO
        || p.x >= Fx::from_num(map.width())
        || p.y >= Fx::from_num(map.height())
    {
        return false;
    }
    map.tag_at(p, Layer::Buildings) == TAG_NONE
}

/// Тег полуклетки под ногами — «вода или кромка» (miscext.script:422:
/// `water`, `landborder`, `waterborder`): юнит с `essential_birth` здесь
/// ТОНЕТ, когда паром убрал аппарель.
fn drowns_at(map: &Map, p: V2) -> bool {
    matches!(
        map.tag_at(p, Layer::Units),
        TAG_WATER | TAG_LANDBORDER | TAG_WATERBORDER
    )
}

/// `_unit_CanGoInside` (unit.script:10048-10056) для цели-юнита плюс общие
/// условия `_unit_UnitsCanGoInside` (`:10060-10090`): цель — транспорт с
/// местом и опущенной аппарелью, клетка точки сбора не застроена
/// (`GetMapCollisionTag(rally, true) < gc_collisiontag_building`, `:10080-10082`);
/// кандидат — не здание, `media = land`, не спрятан, свой (чужого оригинал
/// сажает и тут же выгоняет, miscext.script:385-390 — у нас просто не
/// сажаем, как у шахты).
fn can_board(w: &World, unit: UnitId, ferry: UnitId) -> bool {
    let (Some(u), Some(f)) = (w.unit(unit), w.unit(ferry)) else {
        return false;
    };
    if unit == ferry || u.is_inside() || u.owner != f.owner {
        return false;
    }
    let uc = &w.classes[u.class as usize];
    if uc.media != crate::class::MEDIA_LAND {
        return false;
    }
    let fc = &w.classes[f.class as usize];
    if !fc.is_transport() {
        return false;
    }
    match f.rally {
        Some(r) => w.map.tag_at(r, Layer::Buildings) < TAG_BUILDING,
        None => false,
    }
}

/// `ordcount` кандидата (player.script:1274-1290) — только у крестьянина
/// (`usage = peasant`), у остальных ноль: −1 без приказов, иначе число подряд
/// идущих `gotomine`/`gototransport` с головы очереди.
fn ord_count(w: &World, u: &Unit) -> i64 {
    if w.classes[u.class as usize].usage != crate::class::USAGE_PEASANT {
        return 0;
    }
    if matches!(u.order, Order::Idle) {
        return -1;
    }
    (0..crate::orders::MAX_ORDERS)
        .take_while(|i| {
            matches!(
                crate::orders::slot(u, *i),
                Order::GoInside { .. } | Order::GoTransport { .. }
            )
        })
        .count() as i64
}

/// `_player_OrderUnitsToGoInside` (player.script:1246-1356) для цели-парома:
/// кандидаты сортируются по `dist + ordcount·100000`, приказ получают первые
/// `maxinside − inside`, каждый — `_unit_OrderGoInside` (unit.script:5566-5583)
/// с точкой = конец аппарели (`_unit_GetAbsLastExitPoint`, miscext.script:371).
///
/// `clear` — `bClearOrders`: очередь стирается только по нему
/// (player.script:1340-1341), сам приказ кладётся с `bClearOrders = False`
/// (`:5583`). По кадру владельца 2026-09-04 ткнуть можно и в ИДУЩИЙ паром
/// (`docs/port/bricks/N-R19.md`) — но приказ всё равно упрётся в `bRally`:
/// у плывущего парома аппарель поднята, и [`can_board`] его отсеет, как
/// `_unit_UnitsCanGoInside` (`:10078`).
pub(crate) fn order_board(w: &mut World, units: &[UnitId], ferry: UnitId, clear: bool) {
    if w.unit(ferry).is_none() {
        return;
    }
    let free = capacity(w, ferry) - occupied(w, ferry);
    if free <= 0 {
        return;
    }
    let Some(goal) = ramp_end(w, ferry) else {
        return;
    };
    let trg = w.unit(ferry).map(|u| u.pos).unwrap_or(goal);
    let mut cand: Vec<(Fx, u32)> = Vec::new();
    for id in units {
        if !can_board(w, *id, ferry) {
            continue;
        }
        let u = w.unit(*id).expect("проверено can_board");
        let dist = (trg - u.pos).len() + Fx::from_num(ord_count(w, u) * 100_000);
        if !cand.iter().any(|(_, ix)| *ix == id.index) {
            cand.push((dist, id.index));
        }
    }
    cand.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    let goal = w.map.clamp(goal);
    for (_, index) in cand.into_iter().take(free as usize) {
        // `_unit_OrderGoInside` проверяет место ещё раз (unit.script:5574).
        if occupied(w, ferry) >= capacity(w, ferry) {
            break;
        }
        let u = &mut w.units[index as usize];
        crate::orders::add(
            u,
            Order::GoTransport {
                target: ferry,
                goal,
                index: NO_CORRIDOR,
            },
            clear,
            false,
        );
        u.chase = None;
        u.stand_ground = false;
    }
}

/// `_unit_DoHideInside` (unit.script:3087-3099) + `_unit_AddInside`
/// (`:3018-3034`): в список носителя, полная очистка приказов, `visual_hide`.
fn hide_inside(w: &mut World, unit: UnitId, ferry: UnitId) {
    let fi = ferry.index as usize;
    w.units[fi].passengers.push(unit);
    let fpos = w.units[fi].pos;
    if let Some(u) = w.unit_mut(unit) {
        crate::orders::clear_orders(u);
        u.chase = None;
        u.walking = false;
        u.aboard = Some(ferry);
        // Спрятанный едет с носителем: позиция ему не нужна, но пусть будет
        // осмысленной для снапшота и клиента.
        u.pos = fpos;
    }
}

/// Кнопка «выгрузить всех» (`unit|unloadall`, `gui/menu.inc/onshortcut.inc:
/// 323-347`): по каждому выделенному отряду берётся первый юнит, гейт —
/// `brally` и `usage = transport` при непустом `inside`, затем
/// `_unit_DoUnitsGoOutside(inside, bDead = False, blan = True)`
/// (unit.script:4543-4578) — по каждому пассажиру С КОНЦА списка
/// [`order_exit_unit`] (`:4573`).
///
/// Обход идёт по КОПИИ списка: `gIntegerList := TIntegerList(pinside)`
/// (`onshortcut.inc:342`) — то же присваивание, что `gIntegerList :=
/// gSelectedObjects` в `control.script:691`, где ссылочная семантика делала
/// бы каждый следующий `gIntegerList.Clear` очисткой выделения. Итог первого
/// нажатия: список `inside` перевёрнут и один приказ `exitunits` с
/// `amount = |inside|` в голове очереди — **последний севший сходит первым**;
/// повторное нажатие при стоящем приказе не меняет ничего (поиск идёт только
/// среди ещё не назначенных, `:4511`).
pub(crate) fn unload_all(w: &mut World, units: &[UnitId]) {
    let mut done: Vec<u32> = Vec::new();
    for id in units {
        let Some(u) = w.unit(*id) else { continue };
        let i = id.index as usize;
        if done.contains(&id.index) || !is_transport(w, i) {
            continue;
        }
        if u.rally.is_none() || u.passengers.is_empty() {
            continue;
        }
        done.push(id.index);
        let list = u.passengers.clone();
        for p in list.into_iter().rev() {
            order_exit_unit(&mut w.units[i], p, true);
        }
    }
}

/// `_unit_OrderExitUnit(goHnd = транспорт, trgHnd = юнит, bDoFirst)`
/// (unit.script:4499-4539), буквально:
///
/// ```text
/// ordCount := orders[0].info.amount                       // :4507 (i = 0)
/// for j := ordCount to insCount-1: если inside[j] = юнит → listInd   // :4511-4516
/// if listInd >= 0:
///    for i := 11 downto 0: если orders[i] = exitunits →      // :4520-4530
///       inside.Exchange(ordCount, listInd); amount := amount+1; break
///    иначе inside.Exchange(0, listInd); AddOrder(exitunits, amount 1, bDoFirst)  // :4532-4536
/// ```
///
/// `ordCount` — `amount` ТЕКУЩЕГО приказа (`var i` без значения = 0): у
/// `exitunits` это число уже назначенных, у любого другого — ноль. Поиск
/// только с `ordCount`: уже стоящий в очереди на выход второй раз не
/// назначается, а севший позже встаёт в хвост назначенных.
fn order_exit_unit(u: &mut Unit, unit: UnitId, first: bool) {
    let ord_count = match u.order {
        Order::ExitUnits { amount } => amount as usize,
        _ => 0,
    };
    let Some(list_ind) = u
        .passengers
        .iter()
        .enumerate()
        .skip(ord_count)
        .find(|(_, p)| **p == unit)
        .map(|(j, _)| j)
    else {
        return;
    };
    let found = (0..crate::orders::len(u))
        .rev()
        .find(|j| matches!(crate::orders::slot(u, *j), Order::ExitUnits { .. }));
    match found {
        Some(j) => {
            if ord_count < u.passengers.len() {
                u.passengers.swap(ord_count, list_ind);
            }
            let slot = if j == 0 {
                Some(&mut u.order)
            } else {
                u.queue.get_mut(j - 1)
            };
            if let Some(Order::ExitUnits { amount }) = slot {
                *amount = amount.saturating_add(1);
            }
        }
        None => {
            u.passengers.swap(0, list_ind);
            // Исполненный Move у нас остаётся в слоте 0 с `arrived = true`
            // (crowd-arrival, `docs/design/ya4-orders.md` §5), тогда как
            // оригинал снимает его по приходе (`onendpointreached.inc:56`).
            // Вставка ПЕРЕД ним вернула бы его после выгрузки с
            // `bexecute := False` — то есть как НОВЫЙ приказ движения,
            // который поднимает аппарель ([`crate::orders`]). Такого Move
            // в оригинале уже нет, поэтому здесь он не сдвигается, а
            // стирается.
            let done = matches!(u.order, Order::Move { arrived: true, .. });
            crate::orders::add(u, Order::ExitUnits { amount: 1 }, done, first);
        }
    }
}

/// `_unit_GoOutside(hnd, bDead = False, bLan)` (unit.script:4460-4495) →
/// `_unit_RemoveFromInside` (`:3036`) → `_unit_OrderLeave(hnd, паром, rally)`
/// (`:4427-4457`): юнит ставится в ПОСЛЕДНЮЮ точку выхода, получает приказ
/// коридора первым с очисткой очереди и тег `essential_birth`.
fn go_outside(w: &mut World, ferry: UnitId, unit: UnitId) {
    let Some(at) = ramp_end(w, ferry) else {
        return;
    };
    let at = w.map.clamp(at);
    if let Some(u) = w.unit_mut(unit) {
        u.aboard = None;
        u.pos = at;
        crate::orders::clear_orders(u);
        crate::orders::add(
            u,
            Order::LeaveTransport {
                ferry,
                index: u8::MAX,
            },
            true,
            true,
        );
    }
}

/// `_unit_TryExitUnits` (unit.script:12168-12190): при `exitDelay = 0` и
/// `amount > 0` выпускается элемент 0 списка, `exitDelay := exitMaxDelay`,
/// `amount − 1`; пустой список — `amount := 0`; `amount <= 0` снимает приказ.
fn try_exit_units(w: &mut World, i: usize) {
    if w.units[i].exit_delay != 0 {
        return;
    }
    let Order::ExitUnits { amount } = w.units[i].order else {
        return;
    };
    if amount == 0 {
        crate::orders::finish(&mut w.units[i]);
        return;
    }
    let ferry = UnitId {
        index: i as u32,
        generation: w.units[i].generation,
    };
    let left = if w.units[i].passengers.is_empty() {
        0
    } else {
        let unit = w.units[i].passengers.remove(0);
        go_outside(w, ferry, unit);
        w.units[i].exit_delay = w.classes[w.units[i].class as usize].exit_delay_ticks;
        amount - 1
    };
    if left == 0 {
        crate::orders::finish(&mut w.units[i]);
    } else {
        w.units[i].order = Order::ExitUnits { amount: left };
    }
}

/// Швартовка: `_unit_CheckTransportOpenTrap` (unit.script:11798-11819) —
/// зовётся из [`crate::movement`], когда паром с приказом `move` в режиме
/// `landing` дошёл и довернулся (`onendpointreached.inc:26-27`,
/// `ondirectionreached.inc:30-35`). Гейт `transport > 0` — там же (`:11802`).
/// Заводит отложенный `SetRallyPoint` на [`OPEN_TRAP_TICKS`].
pub(crate) fn check_open_trap(w: &mut World, i: usize) {
    if !is_transport(w, i) {
        return;
    }
    // Швартовка случается в фазе движения, а счётчик убывает в фазе десанта
    // ТОГО ЖЕ тика; лишняя единица держит наблюдаемую задержку ровно в 26
    // тиков от прихода до точки сбора.
    w.units[i].trap_timer = OPEN_TRAP_TICKS + 1;
}

/// Состояние `SetRallyPoint` (`units/unit.inc/setrallypoint.inc`): последняя
/// точка выхода с поворотом; у транспорта — только если она проходит
/// [`test_exit_point`], иначе лог `Wrong place for rally point` и `bRally`
/// остаётся ложным (десант заперт до новой высадки, спека §10).
fn set_rally_point(w: &mut World, i: usize) {
    let id = UnitId {
        index: i as u32,
        generation: w.units[i].generation,
    };
    let Some(p) = ramp_end(w, id) else {
        return;
    };
    if test_exit_point(&w.map, p) {
        w.units[i].rally = Some(p);
    }
}

/// Мировые точки коридора парома (`ExitPoints` с поворотом на курс).
fn corridor_points(w: &World, ferry: UnitId) -> Vec<V2> {
    let Some(f) = w.unit(ferry) else {
        return Vec::new();
    };
    let c: &UnitClass = &w.classes[f.class as usize];
    (0..c.exit_points.len())
        .filter_map(|k| c.exit_point_abs(f.pos, f.facing, k))
        .map(|p| w.map.clamp(p))
        .collect()
}

/// Фаза десанта: таймеры и выпуск у паромов, приход и коридоры у пассажиров.
/// Порядок обхода — по возрастанию индекса (детерминизм). Стои́т рядом с
/// фазой шахт: у оригинала всё это — ветки того же диспетчера приказов
/// (`_misc_DoProgressOrders`) и тик самого объекта.
pub(crate) fn run(w: &mut World, rejected_builders: &[usize]) {
    let dt = Fx::ONE / Fx::from_num(crate::TICK_RATE);

    // 1. Паромы: `exitDelay` (nothing.inc:167-168), отложенный `SetRallyPoint`
    //    (`GameObjectDelayExecuteState`), выпуск по приказу.
    for i in 0..w.units.len() {
        if !w.units[i].alive || !is_transport(w, i) {
            continue;
        }
        if w.units[i].exit_delay > 0 {
            w.units[i].exit_delay -= 1;
        }
        if w.units[i].trap_timer > 0 {
            w.units[i].trap_timer -= 1;
            if w.units[i].trap_timer == 0 {
                set_rally_point(w, i);
            }
        }
        // Диспетчер обрабатывает один головной приказ (miscext.script:358-359).
        // Снятие выгрузки открывает исследование со следующего тика.
        if let Order::PerformUpgrade(order) = w.units[i].order {
            crate::upgrade::progress_unit(w, i, order);
        } else {
            try_exit_units(w, i);
        }
    }

    // 2. Пассажиры: посадка (диспетчер `gototransport`, miscext.script:361-430)
    //    и коридор выхода (`leavebuilding` у парома, `:431-490`).
    for i in 0..w.units.len() {
        if !w.units[i].alive || w.units[i].is_inside() {
            continue;
        }
        match w.units[i].order {
            Order::GoTransport {
                target,
                goal,
                index,
            } if rejected_builders.binary_search(&i).is_err() => {
                board_step(w, i, target, goal, index, dt)
            }
            Order::LeaveTransport { ferry, index } => leave_step(w, i, ferry, index, dt),
            _ => {}
        }
    }
}

/// Ветка `gototransport` диспетчера (miscext.script:361-430).
fn board_step(w: &mut World, i: usize, target: UnitId, goal: V2, index: u8, dt: Fx) {
    let id = UnitId {
        index: i as u32,
        generation: w.units[i].generation,
    };
    let in_corridor = index != NO_CORRIDOR;
    // Аппарель поднята (или парома нет) — приказ снимается (`:414-428`); юнит
    // в `essential_birth` на воде или кромке при этом тонет (`:422-423`),
    // прочие получают `essential_none` и остаются где стоят.
    let open = w.unit(target).is_some_and(|f| f.alive && f.rally.is_some());
    if !open {
        if in_corridor && drowns_at(&w.map, w.units[i].pos) {
            w.kill(id);
            return;
        }
        w.units[i].walking = false;
        crate::orders::finish(&mut w.units[i]);
        return;
    }
    let f = w.unit(target).expect("проверено выше");
    // Чужой паром — внутрь не пускаем (оригинал сажает и тут же выгоняет,
    // `:385-390`), как у чужой шахты.
    if f.owner != w.units[i].owner {
        crate::orders::finish(&mut w.units[i]);
        return;
    }
    let points = corridor_points(w, target);
    if !in_corridor {
        let eps = crate::mine::reach_eps();
        if (goal - w.units[i].pos).len_sq() > eps * eps {
            return;
        }
        // Дошёл до конца аппарели — врезаем КОРИДОР ВХОДА: точки выхода цели
        // в обратном порядке, кроме последней (`progress/progress.inc/
        // nothing.inc:194-217`, гейт `transport > 0`, `:197`). У парома это
        // одна точка — его центр. Точек меньше двух — прячемся на месте.
    } else if index as usize >= points.len() {
        hide_inside(w, id, target);
        return;
    } else if !crate::corridor::step_to(w, i, points[index as usize], dt) {
        return;
    }
    if let Some(index) = crate::corridor::entry_index(&points, V2::ZERO, goal, index) {
        w.units[i].order = Order::GoTransport {
            target,
            goal,
            index,
        };
        w.units[i].walking = true;
    } else {
        // Конец трека — `move_idle`, диспетчер зовёт `_unit_DoHideInside`
        // (miscext.script:380-385).
        hide_inside(w, id, target);
    }
}

/// Ветка `leavebuilding` диспетчера для парома (miscext.script:431-490) плюс
/// сам коридор (`progress/progress.inc/nothing.inc:219-266`): телепорт в
/// точку 0, ход по точкам до последней, снятие `essential_birth` после
/// `exitCount` точек (`:465-470`). Паром поднял аппарель, а юнит ещё над
/// водой — тонет (`:478-486`, `GetMapCollisionTag(myX, myZ, true) > 0`).
fn leave_step(w: &mut World, i: usize, ferry: UnitId, index: u8, dt: Fx) {
    let id = UnitId {
        index: i as u32,
        generation: w.units[i].generation,
    };
    // Парома не стало — `essential_none`, приказ снимается (`:460-463`): юнит
    // остаётся обычным там, где стои́т.
    let Some(f) = w.unit(ferry) else {
        w.units[i].walking = false;
        crate::orders::finish(&mut w.units[i]);
        return;
    };
    if f.rally.is_none() && w.map.tag_at(w.units[i].pos, Layer::Buildings) > TAG_NONE {
        w.kill(id);
        return;
    }
    let points = corridor_points(w, ferry);
    if points.len() < 2 {
        w.units[i].walking = false;
        crate::orders::finish(&mut w.units[i]);
        return;
    }
    if index == u8::MAX {
        // Путь пришёл: в точку 0 (центр парома) и по аппарели наружу.
        crate::corridor::start_exit(w, i, points[0], points[1]);
        w.units[i].order = Order::LeaveTransport { ferry, index: 1 };
        return;
    }
    let k = index as usize;
    if k >= points.len() {
        w.units[i].walking = false;
        crate::orders::finish(&mut w.units[i]);
        return;
    }
    if crate::corridor::step_to(w, i, points[k], dt) {
        if k + 1 >= points.len() {
            // Прошёл все точки выхода — `essential_none` (`:465-470`); цель
            // приказа — `ordX/ordZ` из `_unit_GetBuildingExitData`
            // (`exitX := rallytmpx`, unit.script:4272-4298; вызов `:4475-4476`)
            // = конец аппарели — уже под ногами, отдельного Move не нужно.
            w.units[i].walking = false;
            crate::orders::finish(&mut w.units[i]);
        } else {
            w.units[i].order = Order::LeaveTransport {
                ferry,
                index: (k + 1) as u8,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `gc_unit_opentraptime = 1.3` с при 20 Гц — 26 тиков без остатка.
    #[test]
    fn open_trap_is_twenty_six_ticks() {
        assert_eq!(OPEN_TRAP_TICKS, 26);
        assert_eq!(
            i64::from(OPEN_TRAP_TICKS),
            13 * i64::from(crate::TICK_RATE) / 10
        );
    }

    /// `_misc_TestTransportExitPoint`: край карты и вода — «не место».
    #[test]
    fn exit_point_needs_free_land_inside_the_map() {
        let mut map = Map::open(8, 8);
        for hx in 0..16 {
            map.set_tag_both(hx, 15, TAG_WATER);
        }
        assert!(test_exit_point(&map, Map::tile_center(3, 3)));
        assert!(!test_exit_point(&map, Map::tile_center(3, 7)), "вода");
        assert!(
            !test_exit_point(&map, V2::new(Fx::from_num(-1), Fx::ONE)),
            "за картой"
        );
        assert!(
            !test_exit_point(&map, V2::new(Fx::from_num(8), Fx::ONE)),
            "за картой"
        );
    }
}
