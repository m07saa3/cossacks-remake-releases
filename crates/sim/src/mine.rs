//! Шахта: крестьяне ВНУТРЬ, непрерывный доход в казну, выход и перегруз.
//!
//! Реверс (пути от `data\` Steam-копии; спека — `docs/spec/mines-fields.md` §6):
//!
//! * шахта — здание `<common>gol/iro/coa` с `usage = gc_obj_usage_mine = 7`
//!   (dmscript.global:314), `peasantabsorber = 5` и `produce[res] = 13`
//!   (unit.script:2311-2323);
//! * приказ «внутрь» раздаёт `_player_OrderUnitsToGoInside`
//!   (player.script:1246-1356): свободных мест = `peasantabsorber +
//!   addpeasantabsorber − (|inside| + insidereserved)`, кандидаты сортируются
//!   по «дистанция + 100000×ordcount», где `ordcount = -1` у юнита без
//!   приказов (player.script:1274-1295);
//! * `_unit_OrderGoInside` (unit.script:5556-5590) ещё раз проверяет место,
//!   увеличивает `insidereserved` и ставит приказ
//!   `gc_obj_order_type_gotomine = 13` (dmscript.global:643); снятие приказа
//!   возвращает резерв (unit.script:2767-2782);
//! * цель приказа — ПОСЛЕДНЯЯ точка выхода цели (`_unit_GetAbsLastExitPoint` +
//!   `_unit_SetSTP`, miscext.script:371-374);
//! * дойдя до неё, крестьянин идёт КОРИДОРОМ ВХОДА: остальные точки выхода
//!   дописаны в хвост трека в обратном порядке
//!   (progress/progress.inc/nothing.inc:194-217), и всё это время у него тег
//!   `essential_birth` (miscext.script:406-407), то есть он не играбелен —
//!   ровно как новорождённый в коридоре ВЫХОДА ([`crate::birth`]);
//! * пройдя коридор до нулевой точки (конец трека = `move_idle`), крестьянин
//!   исполняет `_unit_DoHideInside` (miscext.script:380-385,
//!   unit.script:3085-3099): `visual_hide`,
//!   полная очистка приказов и `_unit_AddInside` — `resincome[i] += produce[i]`
//!   (unit.script:3018-3032);
//! * доход — `_player_ProcessResourceIncome` (player.script:242-266):
//!   `bank = остаток/100 + resincome*32*Δt`, `value = floor(bank/250)`,
//!   недоначисленное копится в сотых. Один крестьянин в золотой шахте даёт
//!   13·32/250 = 1.664 золота в секунду;
//! * выход по приказу — `_unit_TryExitUnits` (unit.script:12168-12191): по
//!   ОДНОМУ крестьянину раз в `exitMaxDelay = 0.5` с (unit.script:2317);
//! * выпущенный идёт КОРИДОРОМ ВЫХОДА, тем же, что и новорождённый:
//!   `_unit_GoOutside` зовёт `_unit_OrderLeave` (unit.script:4476) и ставит
//!   `essential_birth` (`:4477`), а невидимому юниту приход пути врезает
//!   точки выхода в ГОЛОВУ трека, телепортируя его в `ep[0]` внутрь контура
//!   (progress/progress.inc/nothing.inc:219-266). Ведёт его [`crate::birth`];
//! * перегруз (апгрейд откатили, здание сменило владельца): каждый тик
//!   здания наружу выставляется ОДИН крестьянин
//!   (units/building.inc/nothing.inc:472-479);
//! * разрушение шахты убивает ВСЕХ, кто внутри (miscext2.script:4232-4243 →
//!   `_unit_DoUnitsGoOutside(bDead = True)`, unit.script:4559-4564).
//!
//! # Осознанные расхождения (docs/design/m4-mines.md)
//!
//! 1. `counter.resincome` — не поле состояния: считается проходом по зданиям
//!    ([`income`]). Полем остался только остаток накопителя. Тот же приём, что
//!    у `population::farm`: второй источник истины в снапшоте хуже пересчёта.
//! 2. Сортировка кандидатов идёт по ЕВКЛИДОВОЙ дистанции, а не по длине пути
//!    (`_unit_GetPathDistanceByCoord`, player.script:1293) — у нас flow field,
//!    а не путевой граф. Слагаемое `100000×ordcount` сохранено.
//! 3. Транспорт (`transport`, паром) не переносится: кораблей в ядре нет.
//!    В формуле вместимости остаётся только `peasantabsorber`.
//! 4. Захват шахты (`_misc_ChangePlayer`, miscext.script:923-946) не
//!    переносится вместе со всей механикой захвата; перенос `resincome`
//!    при смене владельца у нас произошёл бы сам — доход считается проходом.

use crate::building::{BuildingId, USAGE_MINE};
use crate::class::NUM_RESOURCES;
use crate::fx::{Fx, V2};
use crate::player::{INCOME_SPEED, REMAINS_MULT};
use crate::world::{Order, Unit, UnitId, World};

/// `gc_time_to_frames` (dmscript.global:175) — множитель `resincome` в
/// формуле дохода (player.script:253).
pub const TIME_TO_FRAMES: i64 = 32;

/// Радиус «дошёл до точки входа». Оригинал ловит остановку юнита
/// (`move_idle`, miscext.script:380), у нас — тот же зазор, что у стройки.
pub(crate) fn reach_eps() -> Fx {
    Fx::ONE / 8
}

/// [`Order::GoInside::index`] = «коридор входа ещё не начат»: юнит идёт к
/// последней точке выхода обычным движением и играбелен.
pub const NO_CORRIDOR: u8 = u8::MAX;

/// Умолчание `serde` для [`Order::GoInside::index`].
pub(crate) fn no_corridor() -> u8 {
    NO_CORRIDOR
}

/// Шахта ли это (по классу здания).
pub fn is_mine(w: &World, bi: usize) -> bool {
    w.buildings
        .get(bi)
        .and_then(|b| w.building_classes.get(b.class as usize))
        .is_some_and(|bc| bc.usage == USAGE_MINE || bc.peasant_absorber > 0)
}

/// Вместимость: `peasantabsorber + individual.addpeasantabsorber`
/// (player.script:1258, unit.script:5566).
pub fn capacity(w: &World, bi: usize) -> i64 {
    let Some(b) = w.buildings.get(bi) else {
        return 0;
    };
    let base = w
        .building_classes
        .get(b.class as usize)
        .map(|bc| i64::from(bc.peasant_absorber))
        .unwrap_or(0);
    base + i64::from(b.add_peasant_absorber)
}

/// `TObj.insidereserved` — сколько мест занято идущими внутрь
/// (unit.script:5576, снятие — :2767-2782). НЕ поле состояния: считается
/// проходом по юнитам с приказом «внутрь». Так резерв не может протечь ни при
/// смерти носильщика приказа, ни при перезаписи приказа другой командой — а в
/// оригинале это ровно то, что делает парный декремент.
///
/// Считаются ВСЕ слоты очереди, а не только текущий приказ (кирпич N-K144):
/// инкремент стоит в `_unit_OrderGoInside` на каждый добавленный приказ
/// (unit.script:5576) независимо от `bClearOrders`, а декремент —
/// в `_unit_ClearOrder` по типу приказа СЛОТА (`:2767-2775`), которую
/// `_unit_ClearOrders` зовёт для всех `gc_obj_MaxOrderCount` слотов
/// (`:2874-2878`). Крестьянин с ходом и Shift-входом в хвосте держит место
/// уже сейчас, а не когда дойдёт до входа; Shift дважды — два места, как у
/// парома ([`crate::transport::reserved`]).
pub fn reserved(w: &World, bi: usize) -> i64 {
    let Some(b) = w.buildings.get(bi) else {
        return 0;
    };
    let generation = b.generation;
    let is_mine_order = |o: Order| match o {
        Order::GoInside { target, .. } => {
            target.index as usize == bi && target.generation == generation
        }
        _ => false,
    };
    w.units
        .iter()
        .filter(|u| u.alive)
        .map(|u| {
            (0..crate::orders::len(u))
                .filter(|j| is_mine_order(crate::orders::slot(u, *j)))
                .count() as i64
        })
        .sum()
}

/// Занято мест: сидящие + зарезервированные идущими (player.script:1257).
pub fn occupied(w: &World, bi: usize) -> i64 {
    let Some(b) = w.buildings.get(bi) else {
        return 0;
    };
    b.inside.len() as i64 + reserved(w, bi)
}

/// `counter.resincome[i]` игрока — сумма `produce` по сидящим в шахтах
/// крестьянам (unit.script:3028-3029).
pub fn income(w: &World, owner: u8) -> [i64; NUM_RESOURCES] {
    income_all(w)
        .get(owner as usize)
        .copied()
        .unwrap_or([0i64; NUM_RESOURCES])
}

/// `counter.resincome[i]` ВСЕХ игроков за ОДИН проход по зданиям (кирпич
/// N-P8): [`process_income`] и [`crate::upkeep::run`] звали [`income`] по
/// игроку, то есть обходили список зданий двадцать три раза за тик.
///
/// Сумма целых от порядка слагаемых не зависит (float в ядре запрещён),
/// поэтому результат побитово тот же, что у одиночного [`income`].
pub(crate) fn income_all(w: &World) -> [[i64; NUM_RESOURCES]; crate::world::MAX_PLAYERS] {
    let mut out = [[0i64; NUM_RESOURCES]; crate::world::MAX_PLAYERS];
    for b in w.buildings.iter().filter(|b| b.alive) {
        if b.inside.is_empty() {
            continue;
        }
        let Some(slot) = out.get_mut(b.owner as usize) else {
            continue;
        };
        let Some(bc) = w.building_classes.get(b.class as usize) else {
            continue;
        };
        let n = b.inside.len() as i64;
        for (cell, p) in slot.iter_mut().zip(bc.produce.iter()) {
            if *p > 0 {
                *cell += *p * n;
            }
        }
    }
    out
}

// ---- приказ «внутрь» ----------------------------------------------------

/// `_unit_CanGoInside` (unit.script:10048-10056): цель — шахта, юнит —
/// крестьянин. Общие условия — `_unit_UnitsCanGoInside` (`:10060-10123`):
/// цель достроена (`bbuilt`), у неё `peasantabsorber > 0` или
/// `transport > 0`, есть свободное место (у транспорта — плюс `bRally` и
/// проходимая точка сбора), и в выделении есть хоть один подходящий по типу
/// юнит. ВЛАДЕЛЬЦА ЦЕЛИ НЕ СМОТРИТ НИ ОДНА ИЗ ДВУХ: у оригинала приказ
/// «внутрь» чужой шахте законен, гостя принимают и тут же выставляют
/// (miscext.script:385-391, см. [`hide_inside`]).
///
/// Владелец влияет на допуск в коридор при старте движения
/// (units/unit.inc/ontagstates.inc:697–706, см. `movement::main_pass`).
fn can_go_inside(w: &World, unit: UnitId, bi: usize) -> bool {
    let Some(u) = w.unit(unit) else { return false };
    if u.is_inside() {
        return false;
    }
    if !w
        .classes
        .get(u.class as usize)
        .is_some_and(|c| c.is_peasant())
    {
        return false;
    }
    let b = &w.buildings[bi];
    b.alive && b.built && is_mine(w, bi)
}

/// `ordcount` кандидата (player.script:1274-1290): −1 у юнита без приказов,
/// иначе число подряд идущих приказов «внутрь» (`gotomine`/`gototransport`) с
/// головы очереди — цикл `for j := 0 to gc_obj_MaxOrderCount-1` с `break` на
/// первом же другом типе. Пакет Я4 завёл настоящую очередь, поэтому счёт
/// теперь честный, а не «ровно три значения».
fn ord_count(u: &Unit) -> i64 {
    if matches!(u.order, Order::Idle) {
        return -1;
    }
    (0..crate::orders::MAX_ORDERS)
        .take_while(|i| matches!(crate::orders::slot(u, *i), Order::GoInside { .. }))
        .count() as i64
}

/// `_player_OrderUnitsToGoInside` (player.script:1246-1356).
///
/// `clear` — `bClearOrders` оригинала: очередь стирается ТОЛЬКО по нему
/// (`if (bClearOrders) then _unit_ClearOrders(goHnd)`, player.script:1342–1343),
/// сам `_unit_OrderGoInside` кладёт приказ с `bClearOrders = False`
/// (unit.script:5583). На клике флаг — `(not GetGUIShiftStateShift)`
/// (onmousedown.inc:737), по сети — `clrord` (readorder.inc:38).
pub(crate) fn order_go_inside(w: &mut World, units: &[UnitId], target: BuildingId, clear: bool) {
    if w.building(target).is_none() {
        return;
    }
    let bi = target.index as usize;
    let free = capacity(w, bi) - occupied(w, bi);
    if free <= 0 {
        return;
    }
    let trg = w.buildings[bi].pos();
    // Кандидаты с ключом сортировки; порядок при равенстве — порядок команды
    // (оригинал сортирует нестабильным quicksort по тому же ключу).
    let mut cand: Vec<(Fx, u32)> = Vec::new();
    for id in units {
        if !can_go_inside(w, *id, bi) {
            continue;
        }
        let u = w.unit(*id).expect("проверено can_go_inside");
        let dist = (trg - u.pos).len() + Fx::from_num(ord_count(u) * 100_000);
        if !cand.iter().any(|(_, ix)| *ix == id.index) {
            cand.push((dist, id.index));
        }
    }
    cand.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    for (_, index) in cand.into_iter().take(free as usize) {
        // `_unit_OrderGoInside` проверяет место ещё раз (unit.script:5574).
        if occupied(w, bi) >= capacity(w, bi) {
            break;
        }
        let goal = entry_point(w, bi, w.units[index as usize].pos);
        let u = &mut w.units[index as usize];
        crate::orders::add(
            u,
            Order::GoInside {
                target,
                entry_latched: None,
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

// ---- вход, выход, перегруз ----------------------------------------------

/// `_unit_DoHideInside` (unit.script:3085-3099) + `_unit_AddInside`.
///
/// Прятание БЕЗУСЛОВНО: обработчик конца пути зовёт его до всякой проверки
/// владельца (miscext.script:385). Чужая шахта гостя не отвергает, а
/// принимает и тут же ЗАКАЗЫВАЕТ ЕМУ ВЫХОД (`:386-391` → [`order_exit_first`]).
fn hide_inside(w: &mut World, unit: UnitId, target: BuildingId, guests: &mut Vec<u32>) {
    let bi = target.index as usize;
    w.buildings[bi].inside.push(unit);
    let owner = w.unit(unit).map(|u| u.owner);
    if let Some(u) = w.unit_mut(unit) {
        // Спрятался: приказ «внутрь» исполнен, очередь подтягивается.
        crate::orders::finish(u);
        u.chase = None;
        u.inside = Some(target);
    }
    // `if (GetGameObjectPlayerHandleByHandle(hnd) <>
    //      GetGameObjectPlayerHandleByHandle(trgHnd))` (miscext.script:386):
    // владельцы разошлись — гостя выставляют
    // (`_unit_DoUnitsGoOutside(gIntegerList, false, true)`, `:388-390`).
    if owner.is_some_and(|o| o != w.buildings[bi].owner) {
        order_exit_first(w, bi, unit);
        guests.push(unit.index);
    }
}

/// `_unit_DoUnitsGoOutside(list, bDead = false, bLan = true)`
/// (unit.script:4543-4573) для ОДНОГО юнита.
///
/// С `bDead = false` она НЕ выпускает юнита сама: для каждого элемента списка
/// берётся его STO (цель, `:4567`) и зданию отдаётся приказ
/// `_unit_OrderExitUnit(trgHnd, goHnd, bDoFirst = true)` (`:4569`). Тот
/// (`:4499-4539`) находит юнита в списке `inside`, переставляет его в ГОЛОВУ
/// (`Exchange(0, listInd)`, `:4534` — когда приказа `exitunits` ещё нет; при
/// уже стоящем приказе `Exchange(ordCount, listInd)`, `:4524`, то есть сразу
/// за уже обещанными к выходу) и наращивает счётчик приказа на единицу
/// (`:4525`, `:4535`).
///
/// Значит выставленный чужой шахтой гость уходит ОБЫЧНОЙ очередью выпуска — с
/// паузой `exitMaxDelay` и коридором выхода, — а не мимо неё. У нас счётчик
/// приказа — [`crate::world::Building::exit_amount`], поэтому «сколько уже
/// обещано» и есть `ordCount` оригинала.
///
/// Два факта оригинала наша модель огрубляет СОЗНАТЕЛЬНО.
///
/// 1. `ordCount` читается из НЕИНИЦИАЛИЗИРОВАННОЙ переменной:
///    `var ordCount : Integer = TObj(pObj).orders[i].info.amount` (`:4507`)
///    при объявлении `var i, j : Integer` (`:4502`), а первое присваивание
///    `i` случается только ниже, в цикле `:4520`. То есть слот приказов
///    выбирается мусором. У простаивающей шахты это слот 0 с
///    `info.amount = 0` — ровно наш `exit_amount` в том же состоянии;
///    разойтись мы можем лишь у здания, чей слот 0 занят другим приказом с
///    ненулевым `amount`.
/// 2. Юнит ищется не по всему списку, а НАЧИНАЯ С `ordCount`:
///    `for j := ordCount to insCount-1` (`:4511`). Уже обещанного к выходу
///    оригинал поэтому не находит вовсе (`listInd = -1` — и дальше не
///    делается НИЧЕГО: ни перестановки, ни приказа). Наш `position(...)` по
///    всему `inside` — огрубление: повторный заказ выхода тому же гостю у
///    нас переставит его ещё раз и снова нарастит счётчик.
fn order_exit_first(w: &mut World, bi: usize, unit: UnitId) {
    let b = &mut w.buildings[bi];
    let Some(at) = b.inside.iter().position(|u| *u == unit) else {
        return;
    };
    let head = (b.exit_amount as usize).min(b.inside.len() - 1);
    b.inside.swap(head, at);
    b.exit_amount = b.exit_amount.saturating_add(1);
}

/// `_unit_GoOutside` (unit.script:4460-4495): выпуск крестьянина наружу.
///
/// Порядок оригинала — дословно (`:4465-4477`):
///
/// 1. `_unit_RemoveFromInside` (`:4465`) — из списка `inside`;
/// 2. `_unit_GetBuildingExitData(goHnd, trgHnd, checkRes = FALSE, …)`
///    (`:4475`): `checkRes` ложен, ресурс у точки сбора НЕ ищется
///    (`unit.script:4283-4292` пропускается), и целью приказа остаётся
///    ВРЕМЕННАЯ точка сбора `rallytmpx/rallytmpy` (`:4294-4298`). Шахта
///    получает её наравне с казармой: гейт `bcansetrally` пропускает всё, у
///    чего `peasantabsorber > 0` (`_unit_CanSetRallyPoint`,
///    unit.script:6616);
/// 3. `_unit_OrderLeave(goHnd, trgHnd, x, z)` (`:4476`) — ТА ЖЕ функция, что
///    у новорождённого (`unit.script:4427-4456`): позиция юнита ставится в
///    ПОСЛЕДНЮЮ точку выхода (`:4443`), угол берётся по
///    [`crate::production::leave_facing`] (`:4445-4451`), и выдаётся приказ
///    `gc_obj_order_type_leavebuilding` с `bClearOrders = bDoFirst = True`
///    (`:4454`);
/// 4. тег `essential_birth` (`:4477`).
///
/// Отсюда и КОРИДОР ВЫХОДА: юнит после `visual_hide` невидим, поэтому
/// пришедший путь уходит в ветку «юнит невидим»
/// (`progress/progress.inc/nothing.inc:219-266`) — телепорт в `ep[0]` внутрь
/// контура, показ и врезка точек выхода в голову трека. То есть выпущенный из
/// шахты крестьянин выходит ТЕМ ЖЕ коридором и с той же нулевой точки, что и
/// новорождённый; ведёт его [`crate::birth`].
fn go_outside(w: &mut World, bi: usize, unit: UnitId) {
    let exit = crate::production::exit_point(w, bi);
    let rally = w.map.clamp(w.buildings[bi].rally_tmp);
    let out = crate::production::leave_facing(w, bi);
    if let Some(u) = w.unit_mut(unit) {
        u.inside = None;
        // `SetGameObjectPositionByHandle(goHnd, x, y, z)` (unit.script:4443):
        // юнит встаёт в последнюю точку выхода — и остаётся невидимым, пока
        // не придёт путь ([`crate::world::Unit::is_hidden_at_birth`]).
        u.pos = exit;
        // Наша вольность (та же, что принята для `spawn_produced` в N-K13):
        // `_unit_OrderLeave` юнита НЕ крутит — угол уходит только в приказ
        // (`_unit_AddOrder(…, angle, …)`, unit.script:4454), а фронт оригинал
        // переписывает через тик в `nothing.inc:257` (`ep[0] − ep[1]`).
        // Видно это быть не может: до прихода пути юнит `is_hidden_at_birth`.
        if out != V2::ZERO {
            u.facing = out;
        }
        crate::orders::clear_orders(u);
        if rally != exit {
            crate::orders::add(
                u,
                Order::Move {
                    goal: rally,
                    field: rally,
                    loose_slot: false,
                    attack: false,
                    arrived: false,
                    // Фронт приказа — ТОТ ЖЕ угол `_unit_OrderLeave`
                    // (unit.script:4445-4454): он один на весь приказ
                    // `leavebuilding`, а при поставленной точке сбора равен
                    // нулю, то есть «доворот не заказан».
                    dir: out,
                    landing: false,
                    runaway: false,
                },
                true,
                false,
            );
        }
    }
    // Коридор встаёт ПЕРЕД приказом движения — как `bDoFirst = True`
    // оригинала (unit.script:4454). Точек меньше двух — коридора нет, юнит
    // просто выходит в точку выхода играбельным.
    crate::production::leave_building(w, bi, unit);
}

/// Команда «выпустить наружу»: приказ зданию с счётчиком
/// (`_unit_OrderExitUnit`, unit.script:4499-4539).
pub(crate) fn order_exit(w: &mut World, buildings: &[BuildingId], amount: u16) {
    if amount == 0 {
        return;
    }
    for id in buildings {
        if w.building(*id).is_none() {
            continue;
        }
        let b = &mut w.buildings[id.index as usize];
        b.exit_amount = b.exit_amount.saturating_add(amount);
    }
}

/// Фаза шахт: коридор входа, приход крестьян внутрь, выпуск по приказу,
/// выброс лишних. Порядок обхода — по возрастанию индекса (детерминизм).
pub(crate) fn run(w: &mut World) {
    // Вошедшие за этот такт гости в порядке индекса. AddInside даёт
    // доход владельцу (unit.script:3029), а miscext.script:386–391
    // заказывает выход. Не исполняем новый заказ до первого начисления
    // в process_income. Уже ожидающие выхода не теряют свой такт.
    let mut guests = Vec::new();
    // 1. Приход. Юнит с приказом GoInside доходит до ПОСЛЕДНЕЙ точки выхода,
    //    входит в коридор и прячется, пройдя его до нулевой точки.
    let dt = Fx::ONE / Fx::from_num(crate::TICK_RATE);
    for i in 0..w.units.len() {
        if !w.units[i].alive || w.units[i].inside.is_some() {
            continue;
        }
        let Order::GoInside {
            target,
            entry_latched: Some(latched),
            goal,
            index,
        } = w.units[i].order
        else {
            continue;
        };
        let id = UnitId {
            index: i as u32,
            generation: w.units[i].generation,
        };
        // Цель исчезла — «приказ умер» (miscext.script:414-428): тег
        // возвращается в `essential_none` (:425) и приказ снимается (:428)
        // вместе с резервом. Ветка «утонул на воде или на кромке берега»
        // (:420-423) у шахты недостижима: шахта стоит на суше, и коридор
        // входа целиком лежит в её контуре.
        let Some(b) = w.building(target) else {
            crate::orders::finish(&mut w.units[i]);
            continue;
        };
        if !b.built {
            continue; // вход разрешён только достроенной (unit.script:10034)
        }
        // Шахта сменила владельца, пока крестьянин шёл, — приказ ЖИВ: гейт
        // живости смотрит только на играбельность цели, про владельца в нём
        // ни слова (`GetGameObjectPlayableObjectByHandle(trgHnd)`,
        // miscext.script:365). Конец пути прячет гостя внутрь БЕЗУСЛОВНО
        // (`_unit_DoHideInside`, `:385`), и только потом чужому заказывается
        // выход (`:386-391`) — см. [`hide_inside`].
        let base = b.pos();
        // Гейт врезки коридора `nothing.inc:185`: цель достроена, приказ не
        // `repair` и владелец цели МНЕ НЕ ВРАГ
        // (`gPlayer[my].enemyPlMask and gPlayer[trg].myplmask = 0`;
        // `myplmask = 1 shl id`, player.script:116, поэтому это один бит —
        // [`crate::PlayerState::is_enemy`]). Захваченная ВРАГОМ шахта коридора
        // не даёт. После перехода к нейтралу или союзнику нужен также
        // запомненный на старте trgHnd (ontagstates.inc:697–706).
        let target_is_enemy = w.player(w.units[i].owner).is_enemy(b.owner);
        let class = b.class as usize;

        if index == NO_CORRIDOR {
            // Конец подхода уже проверен движением. Пустой путь снял
            // приказ и резерв до этой фазы (progress/nothing.inc:301–317).
            let eps = reach_eps();
            if (goal - w.units[i].pos).len_sq() > eps * eps {
                continue;
            }
            // Путь дошёл до последней точки выхода — врезаем КОРИДОР ВХОДА
            // (`progress/progress.inc/nothing.inc:194-217`): точки выхода
            // цели дописываются в хвост трека в ОБРАТНОМ порядке, кроме
            // последней (`for j := eCount-1 downto 0`, ветка `j < eCount-1`),
            // то есть трек продолжается `ep[eCount-2] … ep[0]` — внутрь
            // контура здания. Гейт врезки — `peasantabsorber > 0` или
            // `transport > 0` (`:197`), в ядре это ровно шахта.
            //
            // Точек меньше двух — коридора нет (цикл не даёт ни одной
            // врезки), и юнит прячется прямо в точке подхода.
            if !latched || target_is_enemy || !is_mine(w, target.index as usize) {
                hide_inside(w, id, target, &mut guests);
                continue;
            }
        } else {
            // Шаг по коридору проходит сквозь контур здания, как при выходе.
            let Some(&point) = w
                .building_classes
                .get(class)
                .and_then(|bc| bc.exit_points.get(index as usize))
            else {
                hide_inside(w, id, target, &mut guests);
                continue;
            };
            if !crate::corridor::step_to(w, i, w.map.clamp(base + point), dt) {
                continue;
            }
        }

        // STP остаётся точкой выхода здания (miscext.script:371-374),
        // даже если движение закончилось у ближайшей свободной полуклетки.
        let goal = crate::production::exit_point(w, target.index as usize);
        let next = w
            .building_classes
            .get(class)
            .and_then(|bc| crate::corridor::entry_index(&bc.exit_points, base, goal, index));
        if let Some(index) = next {
            w.units[i].order = Order::GoInside {
                target,
                entry_latched: Some(latched),
                goal,
                index,
            };
            w.units[i].walking = true;
        } else {
            // Конец трека — `move_idle` (miscext.script:380-385).
            hide_inside(w, id, target, &mut guests);
        }
    }

    // 2. Выпуск по приказу и выброс лишних — по одному за такт.
    for bi in 0..w.buildings.len() {
        if !w.buildings[bi].alive || !w.buildings[bi].built {
            continue;
        }
        if w.buildings[bi].exit_delay > 0 {
            w.buildings[bi].exit_delay -= 1;
        }
        if w.buildings[bi].exit_delay == 0 && w.buildings[bi].exit_amount > 0 {
            match w.buildings[bi].inside.first().copied() {
                Some(unit) if guests.binary_search(&unit.index).is_ok() => {}
                Some(unit) => {
                    w.buildings[bi].inside.remove(0);
                    go_outside(w, bi, unit);
                    w.buildings[bi].exit_delay = w
                        .building_classes
                        .get(w.buildings[bi].class as usize)
                        .map(|bc| bc.exit_delay_ticks)
                        .unwrap_or(0);
                    w.buildings[bi].exit_amount -= 1;
                }
                // Выпускать некого — приказ снимается (unit.script:12185).
                None => w.buildings[bi].exit_amount = 0,
            }
        }
        // Перегруз: лишний уходит наружу по одному за тик здания
        // (units/building.inc/nothing.inc:472-479).
        if is_mine(w, bi) && w.buildings[bi].inside.len() as i64 > capacity(w, bi) {
            if let Some(unit) = w.buildings[bi].inside.first().copied() {
                w.buildings[bi].inside.remove(0);
                go_outside(w, bi, unit);
            }
        }
    }
}

/// `_player_ProcessResourceIncome` (player.script:242-266) для всех игроков.
///
/// Целочисленная запись формулы оригинала. Остаток хранится в сотых
/// (`mult = 100`), знаменатель — `speed = 250`, поэтому
/// `bank_сотые = остаток + resincome*32*Δt*100`. При Δt = 1/20 с это
/// `остаток + 160*resincome`, а начисление и новый остаток — деление с
/// остатком на `250*100 = 25000`. Ни одной дроби и ни одного float.
pub(crate) fn process_income(w: &mut World) {
    /// `resincome*gc_time_to_frames*Δt*mult` при Δt = 1/TICK_RATE.
    const PER_TICK: i64 = TIME_TO_FRAMES * REMAINS_MULT / crate::TICK_RATE as i64;
    const DEN: i64 = INCOME_SPEED * REMAINS_MULT;
    // Один проход по зданиям на всех игроков (кирпич N-P8): начисление меняет
    // только казну и статистику, а `resincome` от них не зависит.
    let income_by_player = income_all(w);
    for owner in 0..crate::world::MAX_PLAYERS as u8 {
        let inc = income_by_player[owner as usize];
        for (k, amount) in inc.iter().enumerate() {
            // `if (resincome>0)` (player.script:248): нулевой доход остаток
            // не двигает.
            if *amount <= 0 {
                continue;
            }
            let bank = w.player(owner).income_remains[k] + PER_TICK * *amount;
            let value = bank / DEN;
            w.player_mut(owner).income_remains[k] = bank % DEN;
            if value != 0 {
                w.add_resource(owner, k as u8, value);
                // `stat.restotal[i] += value` внутри того же `if (value<>0)`
                // (player.script:257-261): доход шахт — главный источник
                // строки «Всего добыто ресурсов».
                w.stat_mut(owner).add_total(k as u8, value);
            }
        }
    }
}

/// Куда идёт крестьянин, которого послали внутрь.
///
/// `_unit_GetAbsLastExitPoint(trgHnd, true, x, y, z)` (miscext.script:371) —
/// ПОСЛЕДНЯЯ точка секции `ExitPoints` цели, та же самая, в которой у здания
/// рождается новобранец ([`crate::production::exit_point`]). Она лежит уже
/// СНАРУЖИ маски (у `eurgol` это `(-1.69, 1.68)` при маске 8×10 полуклеток —
/// `data/game/var/objcustom.cfg:10553-10557` и
/// `data/objects/buildings/eurgol.prop:50-61`), поэтому цель достижима
/// обычным движением, а внутрь контура юнита ведёт уже КОРИДОР ВХОДА
/// ([`run`]).
///
/// Точка одна на всех входящих: распределения по слотам у оригинала нет
/// (спека `revision-states-vs-sim.md` §11.10 п. 3).
///
/// # Вырожденный случай `exitCount = 0`
///
/// Секции `ExitPoints` у здания нет — `_unit_GetAbsLastExitPoint` отдаёт
/// ЦЕНТР здания, и движок оригинала спокойно ведёт туда юнита. У нас центр
/// недостижим: занятость честно полуклеточная — по маске `.prop`, клетка в
/// клетку (`World::set_building_occupancy` → `set_footprint_occupancy`,
/// crates/sim/src/world/buildings.rs:355-384), — и середина маски заведомо
/// занята, а движение в занятую полуклетку не ступает. (Огрубление до тайла
/// было ДО пакета Ф1 и к делу не относится: и оно, и полуклеточное хранение
/// закрывают середину контура одинаково.) Поэтому в этом — и только в
/// этом — случае целью остаётся ТОЧКА ПОДХОДА, как у сдачи ресурса на склад
/// ([`crate::economy`]). Ни у одной шахты и ни у одного парома поставки
/// секция не пуста, так что ветка живёт только для рукодельных классов
/// тестов.
pub fn entry_point(w: &World, bi: usize, from: V2) -> V2 {
    let has_points = w
        .buildings
        .get(bi)
        .and_then(|b| w.building_classes.get(b.class as usize))
        .is_some_and(|bc| !bc.exit_points.is_empty());
    if has_points {
        return crate::production::exit_point(w, bi);
    }
    crate::economy::approach_point(w, bi as u32, from)
        .unwrap_or_else(|| crate::production::exit_point(w, bi))
}
