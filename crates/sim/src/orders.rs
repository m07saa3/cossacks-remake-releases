//! Очередь приказов юнита — `TObj.orders[12]` оригинала.
//!
//! Спека — `docs/spec/orders.md`, разбор — `docs/design/ya4-orders.md`.
//! Планка сверки — **data**: каждое число со ссылкой `файл:строка`.
//!
//! # Что это
//!
//! Отдельной «системы приказов» в Cossacks 3 нет: есть массив из двенадцати
//! слотов внутри самого объекта (`TObj.orders`, `dmscript.global:1763`,
//! `gc_obj_MaxOrderCount = 12`, `dmscript.global:113`) и **единственная точка
//! вставки** `_unit_AddOrder` (`unit.script:4304-4389`), в которую пишут
//! интерфейс, сеть, компьютерный игрок и сам юнит (самозащита, отход,
//! контратака). Исполняется всегда приказ №0.
//!
//! # Как это хранится у нас
//!
//! Слот №0 — поле [`Unit::order`], слоты 1..11 — [`Unit::queue`]. Разделение
//! не косметическое: приказ №0 у оригинала тоже особенный (его и только его
//! разбирает диспетчер `_misc_DoProgressOrders`, `miscext.script:110-662`), а
//! у нас за него держится весь остальной код ядра — движение, экономика,
//! стройка. Ёмкость та же: `1 + 11 = 12`.
//!
//! **Инвариант — плотность.** Дырок не бывает: `_unit_RemoveOrder`
//! (`unit.script:2837-2842`) после очистки слота зовёт `_unit_SortOrders`
//! (`:2812-2833`), который сдвигает все непустые приказы к началу, сохраняя
//! относительный порядок. У нас это `Vec` без пустых элементов плюс правило
//! «`order == Idle` ⇒ `queue` пуста».
//!
//! `TOrder.static` у автоматического приказа корабля бота
//! (`units/unit.inc/nothing.inc:288`) сохраняет его при очистке очереди
//! (`unit.script:2876`). При записи в слот признак сбрасывается (`:4367`).

use crate::world::{Order, Unit};

/// `gc_obj_MaxOrderCount = 12` (`dmscript.global:113`) — сколько приказов
/// вмещает юнит вместе с текущим.
pub const MAX_ORDERS: usize = 12;

/// Признак `TOrder.static` для слота, включая текущий приказ.
pub fn is_static(u: &Unit, i: usize) -> bool {
    i < MAX_ORDERS && u.static_orders & (1 << i) != 0
}

/// Сколько приказов сейчас в очереди (вместе с текущим).
pub fn len(u: &Unit) -> usize {
    if matches!(u.order, Order::Idle) {
        0
    } else {
        1 + u.queue.len()
    }
}

/// Приказ слота `i` (0 — текущий); за пределами очереди — [`Order::Idle`],
/// как `gc_obj_order_type_none` в пустом слоте оригинала.
pub fn slot(u: &Unit, i: usize) -> Order {
    match i {
        0 => u.order,
        _ => u.queue.get(i - 1).copied().unwrap_or(Order::Idle),
    }
}

/// `_unit_AddOrder` (`unit.script:4304-4389`) — единственная точка вставки.
///
/// ```text
/// 0.  мёртвому приказ не добавляется                                  // 4311
/// 1.  bClearOrders  → ind := 0, _unit_ClearOrders                     // 4315-4319
/// 2.  bDoFirst      → ind := 0, orders[0].bexecute := False,
///                     _unit_OrdersOffset(0, 1) — 12-й приказ ТЕРЯЕТСЯ // 4320-4327
/// 3.  иначе         → первый пустой слот (append),
///                     попутно запомнив первый gainres                 // 4330-4347
/// 4.  нашёлся gainres → новый приказ встаёт ПЕРЕД ним                 // 4349-4356
/// 5.  ind >= 0 → запись; иначе приказ МОЛЧА теряется                  // 4358
/// ```
/// Решение владельца от 23.12.2026 (`M4-worker-stop.md`, §3.3): обычный
/// приказ очищает очередь. При добавлении без очистки новый приказ занимает
/// место активного Gather; будущий Gather сохраняет прежнее правило вставки.
/// Служебная вставка `first` сохраняет прерванный приказ.
///
/// Возвращает `true`, если приказ попал в очередь. `false` — юнит мёртв,
/// очередь полна (переполнение у оригинала молчаливое: `if (ind>=0)`,
/// `unit.script:4358`) либо на вход подали [`Order::Idle`]
/// (= `gc_obj_order_type_none`, такой «приказ» не добавляют никогда).
pub fn add(u: &mut Unit, order: Order, clear: bool, first: bool) -> bool {
    if matches!(order, Order::Idle) || !u.alive {
        return false;
    }
    if clear {
        clear_orders(u);
        // bClearOrders выбирает слот 0 даже после сохранения static
        // (unit.script:4315–4320, 4358–4367).
        if !first {
            set_current(u, order);
            return true;
        }
    }
    if first {
        // Вставка в голову: текущий приказ едет в слот 1 уже со снятым
        // `bexecute` (unit.script:4325 — флаг снимается ДО сдвига), то есть
        // по возвращении к нему путь будет построен заново.
        if matches!(u.order, Order::Idle) {
            set_current(u, order);
        } else {
            restart(&mut u.order);
            if matches!(order, Order::Gather { .. }) {
                // При bDoFirst цель сбрасывается лишь для gainres поверх
                // gainres (unit.script:4323–4324).
                restart_gather(&mut u.order);
            }
            if u.queue.len() >= MAX_ORDERS - 1 {
                u.queue.pop(); // слот 11 теряется (unit.script:2852-2853)
            }
            let prev = std::mem::replace(&mut u.order, order);
            u.queue.insert(0, prev);
            u.static_orders = (u.static_orders << 1) & ((1 << MAX_ORDERS) - 1);
            on_current_started(u);
        }
        return true;
    }
    // M4-worker-stop §3.3, §7: работа, уже начатая по Gather, уступает
    // место новому приказу без автоматического возврата. Даже новый явный
    // Gather заменяет текущий сбор; другие слоты очереди сохраняются.
    if matches!(u.order, Order::Gather { .. }) {
        set_current(u, order);
        return true;
    }
    // Будущий Gather пропускает новый приказ вперёд себя (unit.script:
    // 4344-4356). При сдвиге последнего слота за пределы очереди он теряется
    // (_unit_OrdersOffset, unit.script:2846-2865).
    if let Some(index) = u
        .queue
        .iter()
        .position(|o| matches!(o, Order::Gather { .. }))
    {
        if len(u) >= MAX_ORDERS {
            u.queue.pop();
        }
        if let Some(deferred) = u.queue.get_mut(index) {
            restart_gather(deferred);
        }
        u.queue.insert(index, order);
        let lower = (1 << (index + 1)) - 1;
        u.static_orders =
            (u.static_orders & lower) | ((u.static_orders & !lower) << 1 & ((1 << MAX_ORDERS) - 1));
        return true;
    }
    if len(u) >= MAX_ORDERS {
        return false;
    }
    if matches!(u.order, Order::Idle) {
        set_current(u, order);
    } else {
        u.queue.push(order);
    }
    true
}

/// Приказ №0 ИСПОЛНЕН: снять его и подтянуть очередь
/// (`_unit_RemoveOrder(hnd, 0)`, `unit.script:2837-2842`).
pub fn finish(u: &mut Unit) {
    u.static_orders >>= 1;
    let next = if u.queue.is_empty() {
        Order::Idle
    } else {
        u.queue.remove(0)
    };
    u.order = next;
    on_current_started(u);
}

/// Удалить приказ слота `i` с уплотнением (`_unit_RemoveOrder`,
/// `unit.script:2837-2842`).
pub fn remove(u: &mut Unit, i: usize) {
    if i == 0 {
        finish(u);
    } else if i - 1 < u.queue.len() {
        u.queue.remove(i - 1);
        let lower = (1 << i) - 1;
        u.static_orders = (u.static_orders & lower) | ((u.static_orders >> 1) & !lower);
    }
}

/// `_unit_ClearOrders` (`unit.script:2870-2879`) — сохранить static и уплотнить.
pub fn clear_orders(u: &mut Unit) {
    if u.static_orders != 0 {
        for i in (0..len(u)).rev() {
            if !is_static(u, i) {
                remove(u, i);
            }
        }
        return;
    }
    u.order = Order::Idle;
    u.track_end = None;
    u.queue.clear();
}

/// Отмена старого действия (`unit.script:4773`, `miscext.script:314`).
/// Проектный критерий N-K151 (§7 orders-interruptions.md): отменить замах
/// или переход до удара, сохранив паузу уже состоявшегося удара. У рукопашного
/// слота эту паузу дополнительно держит клип (`combat::fire`).
pub(crate) fn interrupt_attack(u: &mut Unit) {
    u.attack_state = None;
    if !u.clip_after_strike {
        u.clip_ticks = 0;
    }
}

/// `_misc_ChangePlayer` (`miscext.script:902-911`): при смене владельца
/// **выживают только приказы Move**, все остальные удаляются. Флаги
/// `bstandground`/`bsearchenemy` не трогаются.
pub fn keep_move_only(u: &mut Unit) {
    u.static_orders = 0;
    u.art_target = None;
    u.queue.retain(|o| matches!(o, Order::Move { .. }));
    if !matches!(u.order, Order::Move { .. }) {
        finish(u);
        // Слот 0 мог оказаться не-Move и после подтягивания очереди: в
        // очереди остались только Move, поэтому одного шага хватает.
    }
}

/// Сменить приказ №0 и применить теги старта приказа.
fn set_current(u: &mut Unit, order: Order) {
    u.static_orders &= !1;
    u.order = order;
    on_current_started(u);
}

/// `TOrder(orders[0]).bexecute := False` (`miscext.script:869-870`) — «запусти
/// текущий приказ заново». Оригинал делает это перед поиском новой цели у
/// трупа: юнит, шедший к убитому, обязан построить путь сызнова.
pub fn restart_current(u: &mut Unit) {
    restart(&mut u.order);
}

/// `bexecute := False` (`unit.script:4325`, `4353`): приказ, который сдвинули
/// вниз, при возвращении начинается заново — путь строится сызнова, «я уже
/// пришёл»/«я уже стою и работаю» сбрасывается.
fn restart_gather(order: &mut Order) {
    if let Order::Gather {
        node,
        point,
        phase,
        cooldown,
        goal,
        stop,
        hitting,
        stand,
        ..
    } = order
    {
        // _unit_AddOrder снимает trg и bexecute (unit.script:4351–4356).
        // Возврат начинает поиск от точки приказа (miscext.script:290–304).
        *node = crate::world::NodeId::NONE;
        *phase = crate::economy::GatherPhase::ToNode;
        *goal = *point;
        *cooldown = 0;
        *stop = false;
        *hitting = false;
        *stand = 0;
    }
}

fn restart(order: &mut Order) {
    match order {
        Order::Move { arrived, .. } => *arrived = false,
        Order::Gather { stop, .. } => *stop = false,
        Order::Build { working, .. } => *working = false,
        // У охраны рабочие поля есть (STP и «идёт ли»): приказ, вернувшийся
        // из очереди, обязан выбрать точку заново — ровно то, что делает
        // `bexecute := False` у оригинала.
        Order::Guard { moving, .. } => *moving = false,
        // При новом execute_move заново запоминается цель входа
        // (ontagstates.inc:697–706), даже если сменился её владелец.
        Order::GoInside {
            entry_latched,
            index,
            ..
        } => {
            *entry_latched = None;
            *index = crate::mine::NO_CORRIDOR;
        }
        // У обстрела точки рабочих полей нет вовсе (приказ = одна точка,
        // unit.script:5268), перезапускать нечего.
        // Коридор выхода из очереди не возвращается: он ставится ПЕРВЫМ и
        // снимается сам ([`crate::birth`]). Перезапускать в нём нечего —
        // индекс точки и счётчик простоя ведёт сам коридор.
        // При посадке на паром и в обоих корабельных коридорах индекс
        // точки ведёт сама фаза [`crate::transport`]. У приказа «выпустить»
        // рабочих полей нет.
        Order::Idle
        | Order::Fishing { .. }
        | Order::Attack { .. }
        | Order::AttackPoint { .. }
        | Order::LeaveBuilding { .. }
        | Order::GoTransport { .. }
        | Order::ExitUnits { .. }
        | Order::PerformUpgrade(_)
        | Order::LeaveTransport { .. } => {}
    }
}

/// Теги состояния в момент ЗАПУСКА приказа (`bDoPosition and not bexecute`,
/// `miscext.script:613-632`). Наблюдаемая часть — «оружие в руках»:
///
/// * обычный Move → `gc_statetag_weapon_none` (`miscext.script:623`): юнит
///   идёт походной анимацией `walk`, копьё на плече;
/// * attack-move → `gc_statetag_weapon_0` (`:626`) — **сразу, в момент
///   приказа, до всякого контакта**: `walk0`, копьё опущено. Это НЕ
///   «включить оружие», а присвоение группе `weapon` ЗНАЧЕНИЯ 0, то есть и
///   обнуление НОМЕРА СЛОТА: отстрелявшийся мушкетёр (слот 1, тег липкий)
///   по атак-муву идёт `walk0`, а не `walk1`. Так же делает ПАТРУЛЬ
///   (`_unit_SetTagStates(hnd, gc_statetag_weapon_0)`, `miscext.script:585`) —
///   приказа патруля в ядре пока нет, появится — класть его сюда же;
///   больше `gc_statetag_weapon_0` при СТАРТЕ приказа нигде не ставится
///   (остальные три места — `unit.script:7539`, `:7919`, `:8481` — это выбор
///   слота в самой атаке, у нас — [`crate::combat`]);
/// * `attackobj` → `weapontag := wtag` в каждой ветке `_unit_TryAttack`
///   (`unit.script:8145` — идёт к цели, `:8310` — доворачивается, `:8336` —
///   бьёт);
/// * отход (`runaway`) тег оружия не трогает вовсе (`miscext.script:629`),
///   и остальные приказы тоже.
fn on_current_started(u: &mut Unit) {
    u.track_end = None;
    match u.order {
        Order::Move {
            attack, runaway, ..
        } => {
            // Отход (`runaway`) тега оружия не трогает вовсе
            // (`miscext.script:628-629` — ветка закомментирована): корабль,
            // уплывающий на воду, идёт с тем оружием, что было.
            if !runaway {
                u.weapon_ready = attack;
            }
            if attack {
                // Группе `weapon` присваивается ИМЕННО 0 (`miscext.script:626`),
                // поэтому старый номер слота теряется: новый выберет
                // `combat::acquire` по контакту, а до него юнит идёт `walk0`.
                u.weapon_slot = 0;
            }
            // Транспорт, получивший приказ движения, ПОДНИМАЕТ АППАРЕЛЬ: в
            // ветке `move` диспетчера отменяется отложенный `SetRallyPoint`
            // (`GameObjectCancelDelayExecuteStateByHandle`, miscext.script:
            // 325-326) и сбрасывается rally (`_unit_SetRallyPoint(hnd, 0, 0,
            // false, false)`, `:332-336`); закрытие клипа и `CIMovable` — ещё
            // на выдаче приказа (player.script:503-516). У всех остальных оба
            // поля и так пусты — гейт `usage = transport` здесь лишний.
            u.rally = None;
            u.trap_timer = 0;
        }
        Order::Attack { .. } => u.weapon_ready = true,
        // Обстрел точки — тот же случай, что `attackobj`: `weapontag := wtag`
        // стои́т во всех ветках `_unit_TryAttackPoint` (unit.script:7597 идёт к
        // точке, :7672 доворачивается, :7728 бьёт).
        Order::AttackPoint { .. } => u.weapon_ready = true,
        // Охрана тега оружия не трогает: в её ветке диспетчера `bResetAction`
        // остаётся ложным (`miscext.script:287` — объявление без значения,
        // взводят его только `move` и `gotomine`, `:323`, `:376`), поэтому
        // исполняется голое `_unit_SetTagStates(hnd, gc_statetag_execute_move)`
        // (`:632`).
        Order::Idle
        | Order::Fishing { .. }
        | Order::Gather { .. }
        | Order::Build { .. }
        | Order::GoInside { .. }
        | Order::Guard { .. }
        // Тег оружия у выхода из ворот не трогается: в диспетчере
        // `leavebuilding` идёт своей веткой (`miscext.script:431-490`) и
        // `bResetAction` там не взводится.
        | Order::LeaveBuilding { .. }
        // Посадка на паром взводит `bResetAction` (`miscext.script:376`) —
        // это `execute_move` без тега оружия, как у шахты; коридор выхода и
        // «выпустить» — свои ветки без тега оружия.
        | Order::GoTransport { .. }
        | Order::ExitUnits { .. }
        | Order::PerformUpgrade(_)
        | Order::LeaveTransport { .. } => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::{Fx, V2};
    use crate::world::Order;

    fn mv(n: i64) -> Order {
        let p = V2::new(Fx::from_num(n), Fx::ZERO);
        Order::Move {
            goal: p,
            field: p,
            loose_slot: false,
            attack: false,
            arrived: false,
            dir: V2::new(Fx::ONE, Fx::ZERO),
            landing: false,
            runaway: false,
        }
    }

    fn goal_x(o: Order) -> i64 {
        match o {
            Order::Move { goal, .. } => goal.x.to_num::<i64>(),
            _ => -1,
        }
    }

    fn unit() -> Unit {
        let mut w = crate::world::World::new(
            1,
            crate::map::Map::open(8, 8),
            crate::scenario::m1_classes(),
        );
        let id = w.spawn(0, 0, V2::new(Fx::from_num(4), Fx::from_num(4)));
        w.unit(id).unwrap().clone()
    }

    #[test]
    fn static_slots_follow_shifts_and_survive_clear() {
        let mut u = unit();
        add(&mut u, mv(1), false, false);
        add(&mut u, mv(2), false, false);
        u.static_orders = 1 << 1;
        add(&mut u, mv(3), false, true);
        assert!(is_static(&u, 2));
        remove(&mut u, 1);
        assert!(is_static(&u, 1));
        clear_orders(&mut u);
        assert_eq!(u.order, mv(2));
        assert!(is_static(&u, 0));
        finish(&mut u);
        assert_eq!(u.static_orders, 0);
    }

    /// §11 п. 1: двенадцать приказов влезают, тринадцатый теряется МОЛЧА
    /// (`unit.script:4358` — записи просто не происходит).
    #[test]
    fn queue_holds_twelve_and_drops_the_thirteenth() {
        let mut u = unit();
        for n in 0..12 {
            assert!(add(&mut u, mv(n), false, false), "приказ {n} не влез");
        }
        assert_eq!(len(&u), MAX_ORDERS);
        assert!(!add(&mut u, mv(99), false, false), "13-й обязан потеряться");
        assert_eq!(len(&u), MAX_ORDERS);
        for n in 0..12 {
            assert_eq!(goal_x(slot(&u, n as usize)), n, "порядок очереди");
        }
    }

    /// §11 п. 2: вставка в голову выбрасывает ПОСЛЕДНИЙ приказ
    /// (`unit.script:2852-2853`), длина очереди остаётся 12.
    #[test]
    fn push_front_drops_the_tail() {
        let mut u = unit();
        for n in 0..12 {
            add(&mut u, mv(n), false, false);
        }
        assert!(add(&mut u, mv(77), false, true));
        assert_eq!(len(&u), MAX_ORDERS);
        assert_eq!(goal_x(slot(&u, 0)), 77);
        assert_eq!(goal_x(slot(&u, 1)), 0, "бывший №0 уехал в слот 1");
        assert_eq!(goal_x(slot(&u, 11)), 10, "бывший №11 (goal 11) потерян");
    }

    /// Снятие приказа №0 уплотняет очередь (`_unit_SortOrders`,
    /// `unit.script:2812-2833`): дырок не бывает.
    #[test]
    fn finish_compacts_the_queue() {
        let mut u = unit();
        for n in 0..3 {
            add(&mut u, mv(n), false, false);
        }
        finish(&mut u);
        assert_eq!(len(&u), 2);
        assert_eq!(goal_x(slot(&u, 0)), 1);
        assert_eq!(goal_x(slot(&u, 1)), 2);
        finish(&mut u);
        finish(&mut u);
        assert_eq!(len(&u), 0);
        assert!(matches!(u.order, Order::Idle));
    }

    /// Удаление из середины тоже уплотняет.
    #[test]
    fn remove_in_the_middle_compacts() {
        let mut u = unit();
        for n in 0..4 {
            add(&mut u, mv(n), false, false);
        }
        remove(&mut u, 2);
        assert_eq!(len(&u), 3);
        assert_eq!(goal_x(slot(&u, 0)), 0);
        assert_eq!(goal_x(slot(&u, 1)), 1);
        assert_eq!(goal_x(slot(&u, 2)), 3);
    }

    /// `bClearOrders = True` (ПКМ без Shift, `writemove.inc:122-123`) сносит
    /// всю очередь и ставит приказ единственным.
    #[test]
    fn clear_orders_replaces_the_whole_queue() {
        let mut u = unit();
        for n in 0..5 {
            add(&mut u, mv(n), false, false);
        }
        add(&mut u, mv(42), true, false);
        assert_eq!(len(&u), 1);
        assert_eq!(goal_x(slot(&u, 0)), 42);
    }

    fn gather() -> Order {
        Order::Gather {
            node: crate::world::NodeId {
                index: 0,
                generation: 0,
            },
            point: V2::ZERO,
            kind: crate::economy::RES_WOOD,
            phase: crate::economy::GatherPhase::ToNode,
            cooldown: 0,
            goal: V2::ZERO,
            stop: false,
            hitting: false,
            stand: 0,
        }
    }

    fn build(index: u32) -> Order {
        Order::Build {
            target: crate::BuildingId {
                index,
                generation: 0,
            },
            point: 0,
            goal: V2::ZERO,
            cooldown: 0,
            working: false,
            repair: false,
        }
    }

    /// Решение владельца M4-worker-stop: новый конечный приказ отменяет
    /// начатую добычу, сохраняя накопленную ношу.
    #[test]
    fn finite_orders_replace_active_gathering() {
        let mut repair_order = build(2);
        if let Order::Build { repair, .. } = &mut repair_order {
            *repair = true;
        }
        for order in [build(1), repair_order, mv(5)] {
            for clear in [false, true] {
                let mut u = unit();
                assert!(add(&mut u, gather(), false, false));
                u.carry = crate::economy::Carry {
                    kind: Some(crate::economy::RES_WOOD),
                    amount: 3,
                };
                let carry = u.carry;
                assert!(add(&mut u, order, clear, false));
                assert_eq!(u.order, order);
                assert!(u.queue.is_empty());
                assert_eq!(u.carry, carry);
                finish(&mut u);
                assert_eq!(u.order, Order::Idle);
            }
        }
    }

    #[test]
    fn deferred_gather_reselects_its_resource_from_the_order_point() {
        let mut u = unit();
        let mut active = gather();
        if let Order::Gather {
            point,
            goal,
            hitting,
            cooldown,
            stop,
            stand,
            ..
        } = &mut active
        {
            *point = V2::new(Fx::ONE, Fx::ONE);
            *goal = V2::ZERO;
            *hitting = true;
            *cooldown = 4;
            *stop = true;
            *stand = 3;
        }
        add(&mut u, mv(1), false, false);
        add(&mut u, active, false, false);
        add(&mut u, build(1), false, false);
        finish(&mut u);
        finish(&mut u);
        assert!(matches!(u.order, Order::Gather {
            node: crate::world::NodeId::NONE, point, goal, phase: crate::economy::GatherPhase::ToNode,
            hitting: false, cooldown: 0, stop: false, stand: 0, ..
        } if point == goal && point == V2::new(Fx::ONE, Fx::ONE)));
    }

    #[test]
    fn replacing_active_gather_preserves_other_shift_orders() {
        let mut u = unit();
        add(&mut u, build(0), false, false);
        add(&mut u, gather(), false, true);
        // Поставленный служебной вставкой Gather в слоте 0 может иметь хвост.
        assert!(add(&mut u, build(1), false, false));
        assert!(add(&mut u, mv(2), false, false));
        assert_eq!(u.order, build(1));
        finish(&mut u);
        assert_eq!(u.order, build(0));
        finish(&mut u);
        assert_eq!(u.order, mv(2));
        finish(&mut u);
        assert_eq!(u.order, Order::Idle);
        assert!(u.queue.is_empty());
    }

    #[test]
    fn clear_order_and_stop_cancel_deferred_gathering() {
        for stop in [false, true] {
            let mut u = unit();
            add(&mut u, mv(1), false, false);
            add(&mut u, gather(), false, false);
            add(&mut u, build(0), false, false);
            if stop {
                clear_orders(&mut u);
                assert_eq!(len(&u), 0);
            } else {
                assert!(add(&mut u, build(1), true, false));
                assert_eq!(u.order, build(1));
                assert_eq!(len(&u), 1);
                finish(&mut u);
            }
            assert_eq!(u.order, Order::Idle);
            assert!(u.queue.is_empty());
        }
    }

    #[test]
    fn explicit_gather_after_the_builds_is_preserved() {
        let mut u = unit();
        add(&mut u, gather(), true, false);
        add(&mut u, build(1), true, false);
        let mut explicit = gather();
        if let Order::Gather { kind, .. } = &mut explicit {
            *kind = crate::economy::RES_STONE;
        }
        assert!(add(&mut u, explicit, false, false));
        add(&mut u, build(2), false, false);
        assert_eq!(u.order, build(1));
        finish(&mut u);
        assert_eq!(u.order, build(2));
        finish(&mut u);
        assert!(matches!(
            u.order,
            Order::Gather {
                kind: crate::economy::RES_STONE,
                ..
            }
        ));
        assert!(u.queue.is_empty());
    }

    #[test]
    fn explicit_shift_gather_replaces_active_gather_without_a_hidden_return() {
        let mut u = unit();
        add(&mut u, gather(), false, false);
        let mut explicit = gather();
        if let Order::Gather { kind, .. } = &mut explicit {
            *kind = crate::economy::RES_STONE;
        }
        assert!(add(&mut u, explicit, false, false));
        assert_eq!(u.order, explicit);
        assert!(u.queue.is_empty());
        assert!(add(&mut u, build(1), false, false));
        finish(&mut u);
        assert_eq!(u.order, Order::Idle);
    }

    #[test]
    fn service_order_preserves_active_gather() {
        let mut u = unit();
        add(&mut u, gather(), false, false);
        assert!(add(&mut u, mv(1), false, true));
        assert_eq!(u.order, mv(1));
        assert!(matches!(slot(&u, 1), Order::Gather { .. }));
        finish(&mut u);
        assert!(matches!(u.order, Order::Gather { .. }));
        assert!(u.queue.is_empty());
    }

    /// Приказ, уехавший вниз, возвращается «незапущенным» (`bexecute := False`,
    /// `unit.script:4325`): дошедший юнит после возврата пойдёт снова.
    #[test]
    fn displaced_order_restarts() {
        let mut u = unit();
        add(&mut u, mv(1), false, false);
        if let Order::Move { arrived, .. } = &mut u.order {
            *arrived = true;
        }
        add(&mut u, mv(2), false, true);
        assert!(
            matches!(slot(&u, 1), Order::Move { arrived: false, .. }),
            "сдвинутый приказ обязан начаться заново"
        );
    }

    /// §11 п. 4: смена владельца оставляет ТОЛЬКО приказы Move
    /// (`miscext.script:908-911`).
    #[test]
    fn change_player_keeps_only_move() {
        let mut u = unit();
        add(&mut u, mv(1), false, false);
        add(
            &mut u,
            Order::Attack {
                target: crate::world::Target::Unit(crate::world::UnitId {
                    index: 7,
                    generation: 0,
                }),
                lock: true,
            },
            false,
            false,
        );
        add(&mut u, mv(3), false, false);
        keep_move_only(&mut u);
        assert_eq!(len(&u), 2);
        assert_eq!(goal_x(slot(&u, 0)), 1);
        assert_eq!(goal_x(slot(&u, 1)), 3);
    }

    /// Тот же случай, но не-Move стоит первым: он снимается, очередь
    /// подтягивается.
    #[test]
    fn change_player_drops_leading_attack() {
        let mut u = unit();
        add(
            &mut u,
            Order::Attack {
                target: crate::world::Target::Unit(crate::world::UnitId {
                    index: 7,
                    generation: 0,
                }),
                lock: true,
            },
            false,
            false,
        );
        add(&mut u, mv(3), false, false);
        keep_move_only(&mut u);
        assert_eq!(len(&u), 1);
        assert_eq!(goal_x(slot(&u, 0)), 3);
    }

    /// Атак-мув присваивает группе `weapon` ЗНАЧЕНИЕ 0
    /// (`_unit_SetTagStates(hnd, … or gc_statetag_weapon_0)`,
    /// `miscext.script:626`), то есть обнуляет НОМЕР СЛОТА: мушкетёр,
    /// отстрелявшийся с мушкета (слот 1), по атак-муву идёт с нулевым слотом —
    /// у клиента это `walk0`, а не `walk1`.
    #[test]
    fn attack_move_resets_the_weapon_slot() {
        let mut u = unit();
        u.weapon_slot = 1;
        u.weapon_ready = false;
        let am = match mv(7) {
            Order::Move {
                goal,
                field,
                arrived,
                dir,
                ..
            } => Order::Move {
                goal,
                field,
                loose_slot: false,
                attack: true,
                arrived,
                dir,
                landing: false,
                runaway: false,
            },
            o => o,
        };
        add(&mut u, am, true, false);
        assert!(u.weapon_ready, "атак-мув берёт оружие в руки");
        assert_eq!(
            u.weapon_slot, 0,
            "и обнуляет номер слота (miscext.script:626)"
        );

        // Обычный ход слот не переставляет: там `weapon_none` (`:623`), номер
        // просто перестаёт читаться.
        u.weapon_slot = 2;
        add(&mut u, mv(9), true, false);
        assert!(!u.weapon_ready, "обычный ход убирает оружие");
        assert_eq!(u.weapon_slot, 2, "номер слота обычный ход не трогает");
    }
}
