//! Движение юнитов. Порядок внутри тика детерминирован:
//!
//! 0. Выталкивание из непроходимой клетки и проекция цели приказа на
//!    проходимую ([`unstick_pass`], [`retarget_pass`]) — обе правки разовые:
//!    юнит, накрытый застройкой, обязан выйти наружу, а недостижимая цель
//!    обязана стать достижимой, иначе движение вырождается в топтание у стены.
//! 1. Основной сдвиг по возрастанию индекса: chase-стиринг к боевой цели
//!    (приоритет 1) ЛИБО приказ `Move` — на свободном пути к личному месту,
//!    при обходе по общему полю, у цели с ТОЧНЫМ прибытием. Перед сдвигом —
//!    crowd-arrival (заражение остановкой от вставших соседей с той же целью).
//! 2. Separation по возрастанию индекса: расталкивание перекрывающихся тел
//!    по соседям из 3×3 тайлов решётки, лимит рассмотренных соседей.
//!
//! Вход в заблокированную ПОЛУКЛЕТКУ запрещён везде: полный сдвиг →
//! скольжение вдоль одной из осей → стоим. Решётка соседей (`grid.rs`)
//! остаётся тайловой — она про поиск соседей, не про проходимость.
//! Аллокаций на юнита в тик нет: решётка и flow-кэш переиспользуются из
//! Scratch.

use crate::class::UnitClass;
use crate::flowfield::{FlowCache, RouteStep};
use crate::fx::{fx_sqrt, Fx, V2};
use crate::grid::Grid;
use crate::map::{Locomotion, Map};
use crate::world::{Order, Stance, Target, Unit, World};
use std::collections::BTreeMap;

/// Лимит рассмотренных соседей в separation (контракт: ~12).
const MAX_SEP_NEIGHBORS: u32 = 12;
/// Лимит кандидатов при проверке crowd-arrival (щедрее separation: пропуск
/// вставшего соседа оставил бы юнита толкаться вечно).
const MAX_TOUCH_NEIGHBORS: u32 = 32;

/// Зазор контакта crowd-arrival. Перескочить контакт нельзя: проверка ловит
/// любую глубину сближения (≤, а не полоса), поэтому зазор маленький — так
/// толпа пакуется плотнее и «хвост» из вставших короче.
fn touch_gap() -> Fx {
    Fx::ONE / 16
}

/// Запас зоны построения: ближе (длина своего смещения + запас) к якорю
/// приказа юнит доруливает прямо в личный слот независимо от дальнего пути.
fn formation_margin() -> Fx {
    Fx::from_num(3)
}

/// Радиус действия crowd-arrival вокруг СВОЕЙ клетки: заражение решает
/// «слот занят/недостижим», а не останавливает марш — вдали от слота юнит
/// обязан идти дальше, иначе строй замерзает у первых вставших.
fn near_goal_radius() -> Fx {
    Fx::from_num(2)
}

/// Докуда ищется свободная клетка при выталкивании и при проекции цели:
/// 16 полуклеток = 8 тайлов. Больше самого крупного футпринта игры вдвое
/// (`ukrpor` — 15×11 полуклеток), то есть из середины любого здания выход
/// находится всегда; дальше искать бессмысленно — это уже не «застрял в
/// текстуре», а другая местность.
pub(crate) const FREE_SEARCH_R: i32 = 16;

pub(crate) fn run(w: &mut World) -> Vec<usize> {
    let dt = Fx::ONE / Fx::from_num(crate::TICK_RATE);
    // Забираем derived-структуры из Scratch — паттерн против borrow-конфликтов.
    let grid = std::mem::take(&mut w.scratch.grid);
    let mut flow = std::mem::take(&mut w.scratch.flow);
    // Второй кэш — водный: корабль ищет путь по СВОЕМУ квадродереву
    // (`TopologyGetTopologyQuadTree`, `units/unit.inc/initial.inc:279-285`).
    let mut flow_water = std::mem::take(&mut w.scratch.flow_water);
    flow_water.use_water();
    // Пакетирование заявок пути: бюджет полнокарточных полей — на тик.
    flow.begin_tick();
    flow_water.begin_tick();

    unstick_pass(w);
    let rejected = retarget_pass(w);
    stop_unreachable_pass(w);
    main_pass(w, &grid, &mut flow, &mut flow_water, dt, &rejected);
    separation_pass(w, &grid, dt, &rejected);
    stand_pass(w);

    w.scratch.grid = grid;
    w.scratch.flow = flow;
    w.scratch.flow_water = flow_water;
    rejected
}

/// Способ передвижения юнита — по его классу ([`UnitClass::locomotion`]).
pub(crate) fn loco_of(w: &World, i: usize) -> Locomotion {
    w.classes[w.units[i].class as usize].locomotion()
}

/// Выталкивание из непроходимой клетки — РАЗОВО и наружу по кратчайшему
/// выходу ([`Map::nearest_free`]).
///
/// Зачем нужно. Вход в занятую полуклетку запрещён везде ([`move_allowed`]),
/// поэтому юнит, ОКАЗАВШИЙСЯ внутри футпринта, не может сделать ни одного
/// шага: любой сдвиг отвергается, скольжение по осям — тоже, и он замурован
/// навсегда. Проверка места (`World::unit_in_way`,
/// `_misc_CanPlaceBuilding`, misc.script:5039-5058) закрывает только
/// постановку игроком; внутрь клетки юнит попадает другими путями, и все они
/// штатные:
///
/// * стартовая расстановка ставит здания без проверки места
///   ([`crate::World::place_building_forced`], dogenerate.inc:92-103);
/// * створки ворот занимают свой проём переключением
///   (`World::set_gate_occupancy`, `_misc_OpenCloseGates`,
///   miscext2.script:1754-1765) — закрыть их можно и над чужим телом;
/// * коридор рождения ведёт новорождённого СКВОЗЬ контур здания и
///   выпускает его либо в последней точке, либо по антизависанию
///   (`unit.inc/nothing.inc:149`, [`crate::birth`]) — то есть где придётся;
/// * рельеф меняется под ногами (заливка карманов, [`crate::map`]).
///
/// У оригинала такой развилки нет вовсе: путь там считает движок по своей
/// карте столкновений и «замурованный» объект он всё равно выводит трассой.
/// Наше движение полуклеточное и такой трассы не строит, поэтому выход
/// делается явным шагом. Отступление описано в `docs/design/m4-construction.md`.
fn unstick_pass(w: &mut World) {
    for i in 0..w.units.len() {
        if !w.units[i].is_playable() {
            continue;
        }
        // ВОДНЫЕ сюда не ходят. Для корабля «непроходимо» — вся суша, поэтому
        // выталкивание телепортировало бы на воду каждого, кто оказался на
        // берегу (спущенный со стапеля, перенесённый редактором). У оригинала
        // корабль на суше не телепортируется, а ПОЛУЧАЕТ ПРИКАЗ идти к воде —
        // отдельная ветка `unit.inc/nothing.inc:566-584`, у нас
        // [`crate::naval::run`].
        if w.classes[w.units[i].class as usize].is_water() {
            continue;
        }
        let pos = w.units[i].pos;
        if !w.map.blocked_at(pos) {
            continue;
        }
        if let Some(to) = w.map.nearest_free(pos, FREE_SEARCH_R) {
            w.units[i].pos = to;
        }
    }
}

/// Проекция ЦЕЛИ приказа на проходимую клетку. Цель в занятой полуклетке
/// недостижима: юнит упирается в стену, скользит вдоль неё и не доходит
/// никогда — снаружи это «часть крестьян не строит, а дёргается у стройки».
///
/// Такие цели заводятся штатно: точка строителя сдвигается наружу на
/// `gc_BuilderShift = 0.5` БЕЗ повторной проверки коллизии
/// (unit.script:9042-9057), и у 134 из 263 классов игры хотя бы одна точка
/// после сдвига лежит внутри собственного футпринта; слот строя игрок кладёт
/// куда угодно, в том числе на здание. Оригиналу это не мешает: он ведёт юнита
/// движком и начинает стройку по «движение кончилось»
/// (`gc_statetag_move_idle`, `_unit_TryBuild`, unit.script:9476-9479), а не по
/// расстоянию до точки. Проекция — наш эквивалент: юнит идёт туда, куда
/// физически может встать, то есть вплотную к зданию.
///
/// Правится ПОЛЕ `info` текущего приказа — ровно так же, как диспетчер
/// оригинала переставляет точку занятому строителю
/// (`orders[0].info.x/y := …`, unit.script:9498-9500).
///
/// Для работы, охраны, обстрела и входа проверяем конец пути отдельно
/// от точки действия в [`approach`].
fn retarget_pass(w: &mut World) -> Vec<usize> {
    // Индексы в порядке обхода. После отказа по стройке следующий приказ
    // уже в голове, но исполнить его можно лишь со следующего прохода.
    let mut rejected = Vec::new();
    for i in 0..w.units.len() {
        if !w.units[i].is_playable() {
            continue;
        }
        // Проекция цели считается ПО СВОЕЙ проходимости: у корабля свободна
        // вода, у пехоты — суша.
        let loco = loco_of(w, i);
        // Старый/отложенный Move и изменение карты могут оставить общий
        // якорь в препятствии даже при свободном личном месте.
        if let Order::Move {
            field,
            arrived: false,
            ..
        } = &mut w.units[i].order
        {
            if loco == Locomotion::Land && w.map.blocked_at(*field) {
                if let Some(free) = w.map.nearest_free(*field, FREE_SEARCH_R) {
                    *field = free;
                }
            }
        }
        let order = w.units[i].order;
        match order {
            Order::Move {
                goal,
                arrived: false,
                ..
            } if w.map.blocked_at_loco(goal, loco) => {
                match w.map.nearest_free_loco(goal, FREE_SEARCH_R, loco) {
                    Some(free) => {
                        if let Order::Move { goal, .. } = &mut w.units[i].order {
                            *goal = free;
                        }
                    }
                    // Свободной клетки рядом нет вовсе — идти некуда: юнит
                    // останавливается там, где стои́т (эквивалент `move_idle`),
                    // а не топчется у стены до конца партии.
                    None if loco == Locomotion::Land => {
                        // Пустой путь: Stop (progress/progress.inc/nothing.inc:301–317).
                        crate::orders::clear_orders(&mut w.units[i]);
                        w.units[i].chase = None;
                    }
                    None => mark_arrived(&mut w.units[i].order),
                }
            }
            Order::Build { working: false, .. } if crate::construction::check_approach(w, i) => {
                rejected.push(i);
            }
            _ => {}
        }
    }
    rejected
}

/// `cProgressTestReach = 3` (`units/unit.inc/nothing.inc:537`) — период сверки
/// регионов маршрута в тактах стейт-машины ЮНИТА: 0.3 с у обычного юнита
/// (такт 100 мс) и 0.405 с у крестьянина (135 мс).
pub const TEST_REACH_TICK: u32 = 3;

/// «Цель стала недостижима — стоп» (пункт 4 контракта топологии,
/// `docs/spec/topology.md` §12.1). Оригинал —
/// `data/scripts/units/unit.inc/nothing.inc:538-563` (полный путь важен: файлов
/// с именем `nothing.inc` в игре девять).
///
/// Оригинал (транскрипция):
///
/// ```text
/// const cProgressTestReach = 3;
/// if ((statetag and gc_statetag_move_walk)<>0) and (progresstick mod cProgressTestReach=0)
///    and TObjProp(pobjprop).media<>gc_obj_media_water then
///    if tpCount>0 then
///       var bTest : Boolean;                       // := False по умолчанию
///       if updSTOHnd<>0 then
///          если цель состояния — НЕ здание: bTest := usage<>gc_obj_usage_transport
///       else bTest := True;
///       if bTest then
///          myRegion  := _misc_GetRegionByPos(моя позиция);
///          endRegion := _misc_GetRegionByPos(последняя track-point);
///          if (myRegion>=0) and (endRegion>=0) and (myRegion<>endRegion) then
///             _unit_Stop(myHnd);
/// ```
///
/// Что перенесено буквально: сравниваются регионы ТЕКУЩЕЙ позиции и КОНЦА
/// маршрута; оба обязаны быть известны (`>= 0`, у нас [`Some`]); стоп — это
/// `_unit_Stop`, то есть снос всей очереди приказов и обнуление цели состояния
/// (`unit.script:4767-4774`, у нас — [`crate::orders::clear_orders`] плюс
/// `chase = None`, ровно как в `Command::Stop`).
///
/// **Гейт `mod 3` перенесён честно** (кирпич N-K63). `cProgressTestReach = 3`
/// считается в тактах стейт-машины ЮНИТА, а не в тиках мира и не в тактах
/// глобальной машины: такт юнита — 100 мс (`refunit.prop:169`), у крестьянина
/// 135 мс (`peaaus.prop:19` и ещё семь `pea*.prop`), у корабля и артиллерии
/// 60 мс (`fishboat.prop:43`, `cannon.prop:19`), то есть период
/// проверки — 0.3 с, 0.405 с и 0.18 с. Прежний комментарий выводил период из
/// `gc_progress_Interval = 0.02` и получал 0.06 с — это интервал ГЛОБАЛЬНОЙ
/// машины `gProgress`, у которой свой собственный `progresstick`
/// (спека §10.1, четыре разных счётчика); к `arg_obj.progresstick` он
/// отношения не имеет. Счётчик и накопитель теперь есть — [`crate::cadence`].
///
/// Move и AttackPoint идут без STO. У Guard разрешена только цель-юнит
/// без признака транспорта, у работ и входа STO исключает сравнение
/// (units/unit.inc/nothing.inc:544–552). У погони свой региональный гейт.
///
/// **Гейт воды перенесён** (кирпич N-K73): `media <> gc_obj_media_water`
/// (`nothing.inc:538`) — водный объект по смене региона НЕ останавливается.
/// До появления `UnitClass::media` (N-K68) условие было тождественно истинным
/// и жило комментарием; теперь читается из класса. Наблюдаемо это про паром и
/// рыбацкую лодку: их маршрут пересекает границы сухопутных регионов
/// постоянно, и без гейта они вставали бы на каждом втором тике.
///
/// Граница кирпича — только эта конъюнкция: следом за блоком (`:566-584`) в
/// оригинале идёт САМОСТОЯТЕЛЬНАЯ водная ветка «ship move to water», она сюда
/// не входит и НЕ переносима сегодня. Разбор с якорями — кирпич N-K75,
/// `docs/design/nk75-ship-to-water.md`: не хватает тригонометрии полного круга
/// (`random*360` в `_unit_GetRandomWaterPosition`, `unit.script:11962-11989`)
/// и локомоции по классу — при `Locomotion::Land` у всех
/// (`flowfield.rs`, `map/tags.rs`) корабль на воде оказаться не может, и
/// ветка срабатывала бы у каждого корабля каждые 3.1 с.
fn stop_unreachable_pass(w: &mut World) {
    let mut topo = std::mem::take(&mut w.scratch.topology);
    topo.ensure(&w.map);
    for i in 0..w.units.len() {
        let u = &w.units[i];
        if !u.is_playable() || u.chase.is_some() || !u.walking {
            continue;
        }
        // nothing.inc:537–540. Проверяем последний принятый конец,
        // даже если цель приказа уже перепроецирована на свободную клетку.
        let Some(goal) = u.track_end else { continue };
        // `progresstick mod cProgressTestReach = 0` (`nothing.inc:537`) —
        // такты СТЕЙТ-МАШИНЫ ЮНИТА, значение до инкремента.
        if !crate::cadence::gate(u.progress_tick, u.sm_ticks, TEST_REACH_TICK) {
            continue;
        }
        // `TObjProp(pobjprop).media <> gc_obj_media_water` (`nothing.inc:538`).
        if w.classes[u.class as usize].is_water() {
            continue;
        }
        match u.order {
            Order::Move { arrived: false, .. } | Order::AttackPoint { .. } => {}
            Order::Guard {
                target: Target::Unit(id),
                moving: true,
                ..
            } if w.unit(id).is_some_and(|t| !w.class_of(t).is_transport()) => {}
            _ => continue,
        }
        let (my_region, end_region) = (topo.region_at(u.pos), topo.region_at(goal));
        let (Some(mine), Some(end)) = (my_region, end_region) else {
            continue;
        };
        if mine != end {
            stop_route(&mut w.units[i]);
        }
    }
    w.scratch.topology = topo;
}

/// Пустой трек или остановка по регионам (progress/nothing.inc:301–317,
/// unit.script:4767–4774). Очистка приказов освобождает и резервы входа.
fn stop_route(u: &mut Unit) {
    crate::orders::clear_orders(u);
    u.chase = None;
    crate::orders::interrupt_attack(u);
}

/// Прерванный трек: onendpointreached.inc:46–64. Новый пустой
/// запрос: progress/progress.inc/nothing.inc:313–317.
fn no_route(u: &mut Unit, end: V2) {
    if u.track_end != Some(end) {
        stop_route(u);
        return;
    }
    u.track_end = None;
    // gc_objectEpsilonDist, dmscript.global:817. При равенстве обе
    // проверки строгие. При штатном прибытии снимается только Move.
    let distance = (end - u.pos).len();
    let epsilon = Fx::ONE / 4;
    if distance > epsilon || (distance < epsilon && matches!(u.order, Order::Move { .. })) {
        crate::orders::finish(u);
    }
}

/// Первая попытка замены занятой STP. Верхняя граница 7 полуклеток
/// исключается (init.script:90, cossacks.c:559691–559761). При равенстве
/// выигрывает первая проверенная сторона, затем первое смещение на ней.
fn approach_point(map: &Map, goal: V2, order: Order) -> Option<V2> {
    if !map.blocked_at(goal) {
        return Some(goal);
    }
    let (x, y) = crate::map::half_cell_of(goal);
    for r in 1_i32..7 {
        let mut best = None;
        for i in 0..=2 * r {
            let offset = i - r;
            for (dx, dy) in [(-r, offset), (r, offset), (offset, -r), (offset, r)] {
                if map.blocked_half(x + dx, y + dy)
                    || best.is_some_and(|(distance, _)| offset.abs() >= distance)
                {
                    continue;
                }
                let point = crate::map::half_cell_center(x + dx, y + dy);
                // Точка пути может сместиться, но действие всё равно требует
                // исходной дистанции. Иначе работник встанет у стены с грузом.
                if let Order::Gather { phase, kind, .. } = order {
                    let d2 = (point - goal).len_sq();
                    let in_reach = match phase {
                        crate::economy::GatherPhase::ToNode => {
                            let r = crate::economy::extract_radius(kind);
                            d2 <= r * r // unit.script:9787–9797
                        }
                        crate::economy::GatherPhase::ToStore { .. } => {
                            d2 < crate::economy::drop_radius_sq() // unit.script:9702–9708
                        }
                    };
                    if !in_reach {
                        continue;
                    }
                }
                best = Some((offset.abs(), point));
            }
        }
        if let Some((_, point)) = best {
            return Some(point);
        }
    }
    None
}

/// Путь к личной точке. Для работ и обстрела исходная цель действия
/// остаётся в приказе. У входа движок ведёт коридор от конца подхода.
fn approach(
    w: &mut World,
    i: usize,
    flow: &mut FlowCache,
    blocks: &mut Vec<Option<u64>>,
    goal: V2,
    step: Fx,
) {
    let pos = w.units[i].pos;
    let Some(end) = approach_point(&w.map, goal, w.units[i].order).or_else(|| {
        // У точки над глубокой водой сухопутной STP может не быть даже
        // на шестом кольце. Для выстрела достаточно дойти до дальности
        // ствола (unit.script:7544–7576). Расчёт повторяется на каждом шаге.
        if !matches!(w.units[i].order, Order::AttackPoint { .. }) || !w.map.is_water_at(goal) {
            return None;
        }
        let u = &w.units[i];
        let weapon = crate::upgrade::weapon_of(w, u.owner, u.class, u.weapon_slot)?;
        let range = crate::combat::point_range(w, i, goal, weapon.range_max);
        let firing = goal + (pos - goal).norm().scale(range);
        (!w.map.blocked_at(firing)).then_some(firing)
    }) else {
        no_route(&mut w.units[i], goal);
        return;
    };
    let delta = end - pos;
    let dist = delta.len();
    let direct = march_clear(&w.map, blocks, pos, end);
    let working = matches!(w.units[i].order, Order::Gather { .. } | Order::Build { .. });
    let route = if direct && working && dist > step && FlowCache::in_local_window(pos, end) {
        // На свободном участке сохраняем прежний подход работника
        // по локальному полю и момент сдачи груза.
        RouteStep::Direction(
            flow.local_route(&w.map, pos, end)
                .unwrap_or_else(|| delta.norm()),
        )
    } else if direct {
        RouteStep::Direction(delta.norm())
    } else if working {
        // Дальние подходы к соседним ресурсам и точкам работы делят поле
        // только при наличии пути от общего якоря до личного конца. Иначе
        // очередь личных полей вытесняет их быстрее, чем рабочие идут.
        flow.local_route(&w.map, pos, end)
            .map(RouteStep::Direction)
            .or_else(|| flow.shared_approach(&w.map, pos, end))
            .unwrap_or_else(|| flow.exact_route(&w.map, pos, end))
    } else {
        flow.route(&w.map, pos, end)
    };
    let u = &mut w.units[i];
    match route {
        RouteStep::Pending => (),
        RouteStep::Unreachable => no_route(u, end),
        RouteStep::Direction(dir) => {
            u.track_end = Some(end);
            if let Order::GoInside { goal, .. } | Order::GoTransport { goal, .. } = &mut u.order {
                *goal = end;
            }
            if direct && dist <= step {
                u.pos = end;
                if let Order::Guard { moving, .. } = &mut u.order {
                    *moving = false;
                }
            } else {
                step_unit(w, i, pos, dir.scale(step.min(dist)));
            }
        }
    }
}

/// M4-army37, M4-mountain-route §8. Исходное место может стать изолированным
/// при проекции с препятствия. У диагонали должны быть открыты обе стороны
/// (flowfield.rs, step_allowed), поэтому четырёх закрытых соседей достаточно.
fn isolated_slot(map: &Map, pos: V2, goal: V2) -> bool {
    let (x, y) = crate::map::half_cell_of(goal);
    map.blocked_half(x + 1, y)
        && map.blocked_half(x - 1, y)
        && map.blocked_half(x, y + 1)
        && map.blocked_half(x, y - 1)
        && crate::map::half_cell_of(pos) != (x, y)
}

type SlotKey = (Fx, Fx, (i32, i32));

/// Резервируем места всего приказа, включая отложенные за атакой.
/// Ключ поля сохраняется при раздаче мест свободной группе.
fn reserve_slots(units: &[Unit]) -> BTreeMap<SlotKey, ()> {
    let mut reserved = BTreeMap::new();
    for unit in units.iter().filter(|u| u.is_playable()) {
        for order in std::iter::once(&unit.order).chain(&unit.queue) {
            if let Order::Move {
                field,
                goal,
                loose_slot: true,
                ..
            } = order
            {
                reserved.insert((field.x, field.y, crate::map::half_cell_of(*goal)), ());
            }
        }
    }
    reserved
}

/// Только кандидаты, связанные с уже достижимой точкой. Один локальный
/// поиск от этой точки на все кандидаты, без личных полей по всей карте.
fn replacement_slot(
    map: &Map,
    flow: &mut FlowCache,
    reserved: &BTreeMap<SlotKey, ()>,
    from: V2,
    goal: V2,
    field: V2,
) -> Option<V2> {
    use crate::map::half_cell_of;
    map.nearest_free_where(goal, FREE_SEARCH_R, Locomotion::Land, |p| {
        let cell = half_cell_of(p);
        !reserved.contains_key(&(field.x, field.y, cell))
            && (cell == half_cell_of(from) || flow.local_route(map, p, from).is_some())
    })
}

/// Основной сдвиг: chase либо приказ Move (заражение → точное прибытие →
/// прямая к доступному слоту → flow field).
fn main_pass(
    w: &mut World,
    grid: &Grid,
    land: &mut FlowCache,
    water: &mut FlowCache,
    dt: Fx,
    rejected: &[usize],
) {
    // Карта на протяжении прохода не меняется. На следующем тике (в том
    // числе после загрузки) проходимость снова читаем из актуальной карты.
    let mut march_blocks = Vec::new();
    let mut reserved = None;
    'units: for i in 0..w.units.len() {
        if !w.units[i].is_playable() || rejected.binary_search(&i).is_ok() {
            continue;
        }
        if crate::combat::attack_clip_blocks_move(w, i) {
            continue;
        }
        // Свой кэш путей и своя проходимость — по среде класса.
        let loco = loco_of(w, i);
        let flow: &mut FlowCache = match loco {
            Locomotion::Land => land,
            Locomotion::Ship => water,
        };
        flow.set_requester(i);
        let (pos, order, chase) = {
            let u = &w.units[i];
            (u.pos, u.order, u.chase)
        };
        let (step, weapon) = {
            let (owner, class, slot) = {
                let u = &w.units[i];
                (u.owner, u.class, u.weapon_slot)
            };
            // Скорость и дальность — из `objbase` ВЛАДЕЛЬЦА
            // (`gc_upg_type_speedperc`, `attrangeperc`), а не из класса.
            // Подходим на дальность ВЫБРАННОГО ствола (`combat::select_slots`):
            // пушка с картечью обязана дойти до 8.4 тайла, хотя ядром достаёт
            // на 40.5 (`weapon-slots.md` §4.5).
            (
                crate::upgrade::speed_of(w, owner, class) * dt,
                crate::upgrade::weapon_of(w, owner, class, slot),
            )
        };
        let range = weapon.as_ref().map_or(Fx::ONE, |wp| wp.range_max);

        // Приоритет 0: стойка RUNAWAY — отход от ближайшего врага
        // (`_unit_DoRunAway`, unit.script:7184-7239). Пока враг в радиусе
        // `minattackradius`, отход перекрывает погоню и приказы; врага рядом
        // нет — юнит ведёт себя обычно (падаем ниже).
        if w.units[i].stance == Stance::Runaway {
            if let Some(flee) = runaway_dir(w, grid, i) {
                step_unit(w, i, pos, flee.scale(step));
                continue;
            }
        }

        // Приоритет 1: погоня за боевой целью с обходом препятствий,
        // остановка на дальности оружия (с поправкой на высоту: у
        // оригинала подход к цели считает та же величина `radiusmax+rbonus`,
        // unit.script:8033 — стрелку на холме спускаться не нужно).
        //
        // Идём В ЦЕЛЬ полным шагом, а не «в точку на границе окна»: у
        // оригинала точка ходьбы преследователя — САМА ЦЕЛЬ (`FindSTP`:
        // `stpx := trgX; stpz := trgZ`, где `trgX/trgZ` — позиция цели,
        // спроецированная в мой регион, unit.script:7780, 7790, 7801-7802), а
        // встаёт юнит там, где его застал `bDistanceOk`: вход в атаку сам
        // переносит точку ходьбы в СВОИ ТЕКУЩИЕ координаты
        // (`stpx := GetGameObjectPositionXByHandle(goHnd)`, `:8335-8340`).
        // Поэтому остановка гарантированно ВНУТРИ окна, а не на его кромке —
        // кирпич N-K89. Клип `step.min(dist)` — та же точка ходьбы: дальше
        // цели преследователь не шагает (при `range > 0` до него не доходит).
        if let Some(tid) = chase {
            if let Some(tpos) = w.target_pos(tid) {
                let effective_range = weapon.as_ref().map_or(range, |wp| {
                    crate::combat::effective_range(w, i, tid, tpos, wp)
                });
                let delta = tpos - pos;
                if crate::combat::out_of_max_range(delta, effective_range) {
                    if loco == Locomotion::Ship {
                        step_unit(w, i, pos, delta.norm().scale(step.min(delta.len())));
                    } else if let Some(goal) = w.units[i]
                        .track_end
                        .filter(|_| !w.classes[w.units[i].class as usize].bpriest)
                        .or_else(|| {
                            // Первый шаг новой фоновой цели или отдельный поиск раненых.
                            chase_destination(w, &w.scratch.topology, i, tid, tpos, range)
                        })
                    {
                        w.units[i].track_end = Some(goal);
                        let direction = if march_clear(&w.map, &mut march_blocks, pos, goal) {
                            RouteStep::Direction((goal - pos).norm())
                        } else {
                            flow.route(&w.map, pos, goal)
                        };
                        match direction {
                            RouteStep::Direction(d) if d != V2::ZERO => {
                                step_unit(w, i, pos, d.scale(step.min((goal - pos).len())));
                            }
                            RouteStep::Pending => {}
                            _ => cancel_chase(w, i),
                        }
                    } else {
                        cancel_chase(w, i);
                    }
                } else {
                    w.units[i].track_end = None;
                }
                continue;
            }
            // Цель мертва: по ней не двигаемся, ниже действует приказ
            // (сброс/перевыбор цели — забота combat::acquire).
        }

        // Приоритет 1б: обстрел точки — подход к ТОЧКЕ приказа на дальность
        // выбранного ствола (`_unit_SetSTP(goHnd, tx, tz)` при `bDistanceFar`,
        // unit.script:7545, :7576-7599). Геометрия та же, что у погони, только
        // вместо цели — неподвижная точка, поэтому и остановка считается той
        // же формулой `radiusmax + rbonus` (`:7568`) — с той разницей, что у
        // обстрела точки бонус высоты всегда ×2 (`combat::point_range`).
        //
        // Ближе `radiusmin` оригинал ОТХОДИТ (`_unit_DoRunAway`, `:7603`); у
        // нас автоматического отхода нет (`Stance::Runaway` ставит игрок),
        // поэтому орудие просто стои́т — долг назван в `combat::attack_point_order`.
        let approach_goal = match order {
            Order::AttackPoint { point } => {
                let stop = crate::combat::point_range(w, i, point, range);
                crate::combat::out_of_max_range(point - pos, stop).then_some(point)
            }
            Order::Gather {
                phase: crate::economy::GatherPhase::ToNode,
                node,
                ..
            } if w.units[i].carry.full()
                || (node != crate::world::NodeId::NONE
                    && w.node(node).is_none_or(|n| !n.raised())) =>
            {
                // Экономика ещё выбирает ресурс или переводит полную ношу
                // на склад. Точка приказа сама по себе не является STO
                // (miscext.script:289–304, unit.script:9653–9689).
                None
            }
            Order::Gather {
                phase: crate::economy::GatherPhase::ToNode,
                node: crate::world::NodeId::NONE,
                goal,
                ..
            } if w.map.blocked_at(goal) || !march_clear(&w.map, &mut march_blocks, pos, goal) => {
                None
            }
            Order::Gather {
                phase: crate::economy::GatherPhase::ToStore { store },
                ..
            } if store.and_then(|id| w.building(id)).is_none() => None,
            Order::Guard {
                goal, moving: true, ..
            }
            | Order::Gather {
                goal, stop: false, ..
            }
            | Order::Build {
                goal,
                working: false,
                ..
            }
            | Order::GoTransport { goal, .. } => Some(goal),
            Order::GoInside {
                goal,
                target,
                entry_latched,
                ..
            } => {
                // execute_move (ontagstates.inc:697–706). Смотрим владельца
                // один раз на старте, после ожидания в очереди и до capture.
                if entry_latched.is_none() {
                    let own = w
                        .building(target)
                        .is_some_and(|b| b.built && b.owner == w.units[i].owner);
                    if let Order::GoInside { entry_latched, .. } = &mut w.units[i].order {
                        *entry_latched = Some(own);
                    }
                }
                Some(goal)
            }
            _ => None,
        };
        if let Some(goal) = approach_goal {
            if loco == Locomotion::Ship {
                let delta = goal - pos;
                let dist = delta.len();
                // На последнем шаге Guard не округляем смещение через
                // нормировку. Скользящий вдоль берега корабль ещё не прибыл.
                let d = if matches!(order, Order::Guard { .. }) && dist <= step {
                    delta
                } else {
                    delta.norm().scale(step.min(dist))
                };
                step_unit(w, i, pos, d);
                let u = &mut w.units[i];
                if let Order::Guard { moving, .. } = &mut u.order {
                    // onendpointreached.inc:15–67 — ходьба закончилась,
                    // приказ охраны остаётся активным.
                    *moving = u.pos != goal;
                }
            } else {
                approach(w, i, flow, &mut march_blocks, goal, step);
            }
            continue;
        }
        // Ловля использует водный маршрут, сохраняя собственный приказ
        // и его дробный остаток (unit.script:12039–12049, 12090–12100).
        if let Order::Fishing { goal, .. } = order {
            if let Some(goal) = goal {
                let delta = goal - pos;
                let dist = delta.len();
                let dir = flow.dir(&w.map, pos, goal);
                let d = if dir == V2::ZERO || dist <= step {
                    delta.norm().scale(step.min(dist))
                } else {
                    dir.scale(step)
                };
                step_unit(w, i, pos, d);
            }
            w.units[i].walking = w.units[i].pos != pos;
            continue;
        }
        // Приоритет 3: приказ движения.
        let Order::Move {
            mut goal,
            field,
            loose_slot,
            arrived,
            dir,
            attack,
            landing,
            runaway,
        } = order
        else {
            w.units[i].track_end = None;
            continue;
        };
        if arrived {
            w.units[i].track_end = None;
            // onendpointreached.inc:15–30,60–64: runaway не доворачивается
            // и снимается даже при пустом хвосте.
            if runaway {
                crate::orders::finish(&mut w.units[i]);
            } else {
                finish_move(w, i, dir);
            }
            continue;
        }
        if loco == Locomotion::Land
            && loose_slot
            && w.units[i].squad.is_none()
            && !landing
            && !runaway
            && isolated_slot(&w.map, pos, goal)
        {
            let slots = reserved.get_or_insert_with(|| reserve_slots(&w.units));
            let mut free = replacement_slot(&w.map, flow, slots, pos, goal, field);
            if free.is_none() && field == goal {
                // Изолирован и сам общий ориентир. Проверяем дальний подход
                // через другое место того же приказа. Его полуклетка остаётся
                // занятой в slots, поэтому замена не отнимет её у соседа.
                use crate::map::{half_cell_center, half_cell_of};
                let first = (field.x, field.y, (i32::MIN, i32::MIN));
                let last = (field.x, field.y, (i32::MAX, i32::MAX));
                for (&(_, _, (x, y)), ()) in slots.range(first..=last) {
                    if (x, y) == half_cell_of(goal) || w.map.blocked_half(x, y) {
                        continue;
                    }
                    let other = half_cell_center(x, y);
                    match flow.group_route(&w.map, pos, other) {
                        RouteStep::Pending => continue 'units,
                        RouteStep::Direction(_) => {
                            free = replacement_slot(&w.map, flow, slots, other, goal, field);
                            if free.is_some() {
                                break;
                            }
                        }
                        RouteStep::Unreachable => {}
                    }
                }
            } else if free.is_none()
                && !FlowCache::in_local_window(field, goal)
                && !w.map.blocked_at(pos)
                && FlowCache::supports_connectivity(&w.map)
            {
                // M4-dense-slot. У далёкого якоря окно 49×49 не содержит
                // кандидатов. Проверяем достижимость прямо от бойца.
                if !flow.prepare_connectivity(&w.map) {
                    continue;
                }
                let (px, py) = crate::map::half_cell_of(pos);
                let from = w
                    .map
                    .half_idx(px, py)
                    .expect("свободная клетка внутри карты");
                free = w
                    .map
                    .nearest_free_where(goal, FREE_SEARCH_R, Locomotion::Land, |p| {
                        let cell = crate::map::half_cell_of(p);
                        !slots.contains_key(&(field.x, field.y, cell))
                            && flow.connected(from, w.map.half_idx(cell.0, cell.1).unwrap())
                    });
            } else if free.is_none() {
                // Дальний участок проверяет штатное общее поле. При нехватке
                // бюджета оставляем приказ как есть до следующего тика.
                match flow.group_route(&w.map, pos, field) {
                    RouteStep::Pending => continue,
                    RouteStep::Direction(_) => {
                        free = replacement_slot(&w.map, flow, slots, field, goal, field);
                    }
                    RouteStep::Unreachable => {}
                }
            }
            let Some(free) = free else {
                no_route(&mut w.units[i], goal);
                continue;
            };
            slots.insert((field.x, field.y, crate::map::half_cell_of(free)), ());
            goal = free;
            if let Order::Move { goal, .. } = &mut w.units[i].order {
                *goal = free;
            }
        }
        let field_tile = Map::tile_of(field);

        let delta = goal - pos;
        let dist = delta.len();
        // Crowd-arrival: моя клетка ЗАНЯТА уже вставшим соседом того же
        // приказа, и я в него упёрся — встаю рядом (слот не освободится,
        // толкаться вечно нельзя). Свободная клетка — иду до неё точно;
        // вдали от клетки заражение не действует (марш строем не замерзает).
        if dist <= near_goal_radius()
            && slot_taken(
                &w.map,
                grid,
                &w.units,
                &w.classes,
                i,
                field_tile,
                goal,
                loco == Locomotion::Land
                    && !loose_slot
                    && w.units[i].squad.is_none()
                    && field == goal,
            )
        {
            mark_arrived(&mut w.units[i].order);
            continue;
        }
        // Точное прибытие: последний шаг кладёт юнита ровно в его слот
        // (спецификация — тест movement_arrives_exactly).
        if dist <= step
            && if loco == Locomotion::Land {
                clear_land_segment(&w.map, pos, goal)
            } else {
                move_allowed(&w.map, pos, goal, loco)
            }
        {
            w.units[i].pos = goal;
            mark_arrived(&mut w.units[i].order);
            continue;
        }
        // На открытом марше поле к общему якорю стянуло бы оба фланга
        // в центр. У бойца своя цель (writemove.inc:112–125),
        // доступная по прямой точка может завершать трек (§4.7.1
        // lib-orphans.md). За препятствием сохраняем общее поле обхода.
        let off = (goal - field).len();
        let near = (field - pos).len() <= off + formation_margin();
        // Свободная группа получает личные места в loose_move и при
        // движении с поиском (docs/spec/m4-free-march.md §§2–4).
        // Преследование уже обработано выше.
        let march = !landing
            && !runaway
            && loco == Locomotion::Land
            && match w.units[i].squad {
                Some(_) => !attack || !w.is_bot(w.units[i].owner),
                None => loose_slot && goal != field,
            };
        let d = if loco == Locomotion::Ship {
            // Морской выход и landing используют прежнюю локомоцию.
            if near {
                delta.norm().scale(step)
            } else {
                let fd = flow.dir(&w.map, pos, field);
                if fd == V2::ZERO {
                    delta.norm().scale(step)
                } else {
                    fd.scale(step)
                }
            }
        } else {
            // Если якорь и личное место разделены препятствием, личный
            // маршрут необходим и за пределами near: иначе после обхода
            // кромки общее поле снова потянет к прежнему якорю.
            let personal = w.map.blocked_at(field)
                || (field != goal && !march_clear(&w.map, &mut march_blocks, field, goal));
            let prefer_direct = near || march || personal;
            let clear = (prefer_direct || FlowCache::in_local_window(pos, goal))
                .then(|| march_clear(&w.map, &mut march_blocks, pos, goal));
            if prefer_direct && clear == Some(true) {
                w.units[i].track_end = Some(goal);
                step_unit(w, i, pos, delta.norm().scale(step));
                continue;
            }
            // Граница зоны построения не меняет уже доступный обход:
            // общее поле могло бы вернуть бойца к той же стороне стены.
            if clear == Some(false) {
                if let Some(fd) = flow.local_route(&w.map, pos, goal) {
                    w.units[i].track_end = Some(goal);
                    step_unit(w, i, pos, fd.scale(step));
                    continue;
                }
            }
            // Если локального пути нет, обе стороны границы окна должны
            // вести к одному якорю. Иначе точное поле внутри окна и общее
            // снаружи могут направлять бойца обратно друг к другу.
            // Одиночные приказы, в том числе выходы к разным rallytmp,
            // сохраняют общий обход и внутри near. При недоступном прямом
            // и локальном пути смена поля на этой границе разворачивала бойца.
            let single =
                !loose_slot && field == goal && !landing && !runaway && clear != Some(true);
            let personal_detour = loose_slot && (personal || (march && clear == Some(false)));
            let group = if personal_detour || single {
                match flow.shared_approach(&w.map, pos, goal) {
                    Some(RouteStep::Pending) => continue,
                    Some(route) => route,
                    None if single => flow.group_route(&w.map, pos, field),
                    None => RouteStep::Direction(V2::ZERO),
                }
            } else if personal || near {
                RouteStep::Direction(V2::ZERO)
            } else {
                flow.group_route(&w.map, pos, field)
            };
            match group {
                RouteStep::Direction(fd) if fd != V2::ZERO => fd.scale(step),
                RouteStep::Unreachable if single => {
                    // Общий якорь связан с целью, либо проверяли саму цель.
                    // Второй запрос к той же компоненте только задержал бы Stop.
                    no_route(&mut w.units[i], goal);
                    continue;
                }
                _ if clear.unwrap_or_else(|| march_clear(&w.map, &mut march_blocks, pos, goal)) => {
                    delta.norm().scale(step)
                }
                _ => match flow.exact_route(&w.map, pos, goal) {
                    RouteStep::Direction(d) => d.scale(step),
                    RouteStep::Pending => continue,
                    RouteStep::Unreachable => {
                        no_route(&mut w.units[i], goal);
                        continue;
                    }
                },
            }
        };
        if d != V2::ZERO {
            if loco == Locomotion::Land {
                w.units[i].track_end = Some(goal);
            }
            step_unit(w, i, pos, d);
        }
    }
}

fn mark_arrived(order: &mut Order) {
    if let Order::Move { arrived, .. } = order {
        *arrived = true;
    }
}

/// Юнит пришёл: доворот на ФРОНТ ПРИКАЗА и переход к следующему приказу
/// очереди.
///
/// Оригинал: `OnEndPointReached` спрашивает `_unit_NeedTurn`
/// (`onendpointreached.inc:19`) — расхождение текущего направления со
/// `STArrowAngle` (тем самым `TOrderInfo.dir`, выставленным в момент запуска
/// приказа, `miscext.script:616`) больше `EpsilonAngle = 10°`
/// (`objects/ref/refunit.prop:192`)? Если да — тег `move_turn`, и движок
/// крутит корпус шагом `rotatespeed·2.225` за `TurnStepInterval = 50` мс
/// (`unit.script:10996`, `refunit.prop:191`), то есть ровно за наш тик
/// ([`crate::rotate`]). По завершении — `OnDirectionReached` → `move_idle`
/// (`ondirectionreached.inc:11-12`).
///
/// **Отличие, принятое сознательно:** оригинал снимает исполненный приказ
/// Move СРАЗУ (`onendpointreached.inc:56`, `:64`), у нас он остаётся в слоте 0
/// с `arrived = true`, пока в очереди нет следующего. Причина — crowd-arrival
/// ([`slot_taken`]): наш механизм остановки толпы читает у соседей именно
/// «Move с arrived = true и тем же полем», и без этого маркера строй, дошедший
/// первым, переставал бы держать место за собой. Разбор —
/// `docs/design/ya4-orders.md` §5.
fn finish_move(w: &mut World, i: usize, dir: V2) {
    let step = w.classes[w.units[i].class as usize].turn_step;
    let (facing, aligned) =
        crate::rotate::step_toward(w.units[i].facing, dir, step, crate::combat::epsilon_angle());
    w.units[i].facing = facing;
    if !aligned {
        return;
    }
    // Высадка (кирпич N-K81b): паром довернулся — `OnDirectionReached` зовёт
    // `_unit_CheckTransportOpenTrap` (`ondirectionreached.inc:30-35`; без
    // доворота — сразу `OnEndPointReached`, `onendpointreached.inc:26-27`).
    // Флаг снимается: оригинал снимает сам приказ, а у нас он остаётся в
    // слоте с `arrived = true`, и без сброса аппарель заводилась бы каждый тик.
    if let Order::Move { landing: true, .. } = w.units[i].order {
        crate::transport::check_open_trap(w, i);
        if let Order::Move { landing, .. } = &mut w.units[i].order {
            *landing = false;
        }
    }
    // По запросу владельца attack-move без боевой цели заканчивается
    // походной стойкой. Маркер arrived остаётся для crowd-arrival;
    // сброс attack одноразовый, чтобы последующий самопоиск снова мог
    // взять оружие и удерживать его по правилам боя.
    if let Order::Move { attack, .. } = &mut w.units[i].order {
        if *attack {
            *attack = false;
            w.units[i].weapon_ready = false;
        }
    }
    // Для рыболова завершённый Move освобождает слот для автолова
    // (onendpointreached.inc:63–67, miscext.script:658–661).
    if !w.units[i].queue.is_empty()
        || w.classes[w.units[i].class as usize].usage == crate::naval::USAGE_FISHER
    {
        crate::orders::finish(&mut w.units[i]);
    }
}

/// Клетка занята: уже вставший (arrived) сосед того же приказа стоит НА моей
/// клетке (его тело перекрывает точку goal), и я в него упёрся (касание
/// ≤ r_i + r_j + зазор). Оба условия обязательны: сосед на чужой клетке —
/// обтекаю и иду к своей; сосед на моей, но я ещё далеко — дохожу до контакта.
#[allow(clippy::too_many_arguments)]
fn slot_taken(
    map: &Map,
    grid: &Grid,
    units: &[Unit],
    classes: &[UnitClass],
    i: usize,
    field_tile: (i32, i32),
    goal: crate::fx::V2,
    single_goal: bool,
) -> bool {
    let pos = units[i].pos;
    let r_i = classes[units[i].class as usize].radius;
    let (tx, ty) = Map::tile_of(pos);
    let mut seen = 0u32;
    for dy in -1..=1 {
        for dx in -1..=1 {
            for j in grid.iter_tile(map, tx + dx, ty + dy) {
                let j = j as usize;
                if j == i {
                    continue;
                }
                let o = &units[j];
                if !o.is_playable() {
                    continue;
                }
                seen += 1;
                if seen > MAX_TOUCH_NEIGHBORS {
                    return false;
                }
                // Одинокий приказ выхода/сбора заканчивается у занятого
                // фактического конца пути (onendpointreached.inc:47–67),
                // независимо от прежнего ключа поля соседа.
                let settled = if single_goal {
                    !o.walking
                        && o.chase.is_none()
                        && o.queue.is_empty()
                        && o.attack_state.is_none()
                        && o.clip_ticks == 0
                        && match o.order {
                            Order::Idle => true,
                            Order::Move {
                                arrived: true, dir, ..
                            } => {
                                crate::rotate::step_toward(
                                    o.facing,
                                    dir,
                                    classes[o.class as usize].turn_step,
                                    crate::combat::epsilon_angle(),
                                )
                                .1
                            }
                            _ => false,
                        }
                } else {
                    matches!(o.order, Order::Move { field, arrived: true, .. }
                        if Map::tile_of(field) == field_tile)
                };
                if !settled {
                    continue;
                }
                // Адаптация фактического конца трека: тела и точка goal
                // проверяются тем же радиусом контакта, что у crowd-arrival.
                let touch = r_i + classes[o.class as usize].radius + touch_gap();
                let bumped = (pos - o.pos).len_sq() <= touch * touch;
                let occupies = (goal - o.pos).len_sq() <= touch * touch;
                if bumped && occupies {
                    return true;
                }
            }
        }
    }
    false
}

/// FindSTP (unit.script:7773–7811): доступная цель пути в своём регионе.
/// Topology игнорирует здания, поэтому проверяем и реальную маску движения.
pub(crate) fn chase_destination(
    w: &World,
    topo: &crate::topology::Topology,
    i: usize,
    target: crate::world::Target,
    pos: V2,
    range: Fx,
) -> Option<V2> {
    let c = &w.classes[w.units[i].class as usize];
    let allow = c.is_artillery()
        || target
            .unit()
            .and_then(|id| w.unit(id))
            .is_some_and(|u| w.class_of(u).is_water());
    let radius = if allow {
        // FindSTP ищет без предела, но отбрасывает результат дальше range_max.
        // Окно ceil(range_max) содержит все допустимые варианты.
        range.ceil().to_num::<i32>()
    } else {
        range.floor().to_num::<i32>() + 6
    };
    let my_region = topo.region_at(w.units[i].pos);
    let projected = if let Some(region) = my_region {
        topo.position_in_region(pos, region, radius)?
    } else {
        pos
    };
    // FindSTP обязан оставить конечную точку в регионе бойца и в окне
    // поиска (unit.script:7773–7811). Проекция свободной клетки вокруг
    // результата topology может иначе пересечь стену или предел радиуса.
    let (tx, ty) = crate::map::half_cell_of(pos);
    w.map
        .nearest_free_where(projected, FREE_SEARCH_R, Locomotion::Land, |goal| {
            if my_region.is_some() && topo.region_at(goal) != my_region {
                return false;
            }
            if allow {
                (goal - pos).len_sq() <= range * range
            } else {
                let (gx, gy) = crate::map::half_cell_of(goal);
                gx.abs_diff(tx).max(gy.abs_diff(ty)) <= (radius * 2) as u32
            }
        })
}

pub(crate) fn cancel_chase(w: &mut World, i: usize) {
    let u = &mut w.units[i];
    if matches!(u.order, Order::Attack { .. }) {
        crate::orders::finish(u);
    }
    crate::orders::interrupt_attack(u);
    u.chase = None;
    u.track_end = None;
}

/// Separation: расталкиваются только юниты, которые в этом тике движутся —
/// догоняют цель дальше range_max либо идут по приказу Move. Стоящие в бою
/// (цель в пределах дальности), вставшие (arrived) и бездействующие —
/// неподвижные тела (иначе успокоившаяся толпа и дуэлянты дрожали бы вечно,
/// а state-hash не стабилизировался бы), но соседи учитывают их как
/// препятствия.
/// `TObj.standtime` — счётчик «юнит стои́т» ([`crate::world::Unit::stand_ticks`]).
///
/// Обновляется В КОНЦЕ движения: тег `gc_statetag_move_walk` этого тика уже
/// осел, поэтому счётчик видит ровно то же состояние, что и оригинал,
/// читающий `standtime` из стейт-машины. Инкремента в скриптах не видно —
/// его делает движок (допущение спеки `attackpoint.md` §7 п. 3).
///
/// [`Unit::walking`] выставляет [`separation_pass`] НЕ ВСЕМ: у юнита в
/// коридоре ([`Unit::is_being_born`]) флагом владеет ведущая фаза
/// (`birth`/`mine`/`transport`), расталкивание его не трогает. Поэтому
/// идущий коридором `standtime` не копит (кирпич N-K101).
fn stand_pass(w: &mut World) {
    for u in &mut w.units {
        if !u.alive {
            continue;
        }
        let limit = if matches!(u.order, Order::Fishing { .. }) {
            // standtime > 2 (unit.script:12086).
            2 * crate::TICK_RATE as u8 + 1
        } else {
            crate::combat::acquire::RUNAWAY_DELAY_TICKS + 1
        };
        u.stand_ticks = if u.walking {
            0
        } else {
            u.stand_ticks
                .saturating_add(1)
                // unit.script:8156–8158; gc_unit_runawaydelay=1.3 s
                // (dmscript.global:198), нужен также случай строго > 26.
                .min(limit)
        };
    }
}

fn separation_pass(w: &mut World, grid: &Grid, dt: Fx, rejected: &[usize]) {
    for i in 0..w.units.len() {
        let (pos, class_ix, playable, corridor, order, chase) = {
            let u = &w.units[i];
            (
                u.pos,
                u.class as usize,
                u.is_playable(),
                u.alive && !u.is_inside() && u.is_being_born(),
                u.order,
                u.chase,
            )
        };
        if !playable {
            // Мёртвый и спрятанный внутри объекта никуда не идут — тег
            // `gc_statetag_move_walk` с них снят. А вот юнит В КОРИДОРЕ
            // (`gc_statetag_essential_birth`) идёт, хотя тоже не играбелен:
            // тег на нём стои́т, и оригинал его ЧИТАЕТ — видимый юнит с
            // приказом `leavebuilding`/`leavetransport` БЕЗ `move_walk`
            // считается застрявшим, коридор обрывается в `essential_none`, а
            // приказ снимается (`lib/miscext.script:457-462`). Флагом в
            // коридоре владеет ведущая фаза ([`crate::birth`],
            // [`crate::mine`], [`crate::transport`]); расталкивание его не
            // трогает — иначе выходящий из ворот скользил бы в стойке
            // (кирпич N-K101: `birth` идёт ДО этой фазы, и её обнуление
            // затирало выставленный там `walking`).
            if !corridor {
                w.units[i].walking = false;
            }
            continue;
        }
        let owner = w.units[i].owner;
        if rejected.binary_search(&i).is_ok() || crate::combat::attack_clip_blocks_move(w, i) {
            w.units[i].walking = false;
            continue;
        }
        let weapon = crate::upgrade::weapon_of(w, owner, class_ix as u16, w.units[i].weapon_slot);
        let range = weapon.as_ref().map_or(Fx::ONE, |wp| wp.range_max);
        // Орудие, идущее к точке обстрела, — такой же движущийся, как догоняющий
        // цель: пока не подошло на дальность ствола, оно шагает (main_pass выше).
        let approaching_point = match order {
            Order::AttackPoint { point } => crate::combat::out_of_max_range(
                point - pos,
                crate::combat::point_range(w, i, point, range),
            ),
            _ => false,
        };
        let follows_order = matches!(order, Order::Move { arrived: false, .. })
            || (matches!(order, Order::Fishing { .. }) && w.units[i].walking)
            || matches!(order, Order::Gather { stop: false, .. })
            || matches!(order, Order::GoInside { .. })
            || matches!(order, Order::GoTransport { .. })
            // Охранник, идущий к своей точке сопровождения, — такой же
            // движущийся: расталкивание обязано его видеть, иначе двое
            // охранников одной цели встанут в одну точку.
            || matches!(order, Order::Guard { moving: true, .. })
            || approaching_point;
        let moving = match chase.and_then(|tid| w.target_pos(tid).map(|pos| (tid, pos))) {
            // Погоня: движется, только пока цель дальше эффективной дальности
            // (та же величина, что останавливает стиринг в main_pass).
            Some((tid, tpos)) => {
                let rmax = weapon.as_ref().map_or(range, |wp| {
                    crate::combat::effective_range(w, i, tid, tpos, wp)
                });
                crate::combat::out_of_max_range(tpos - pos, rmax)
            }
            None => follows_order,
        };
        // `gc_statetag_move_walk` — «юнит идёт»: тот же предикат, по которому
        // separation считает юнита подвижным. Читает формула урона (штраф
        // пуле по движущейся быстрой коннице, miscext2.script:335).
        w.units[i].walking = moving;
        if !moving
            || (chase.is_none()
                && !w.class_of(&w.units[i]).is_water()
                && w.units[i].track_end.is_none())
        {
            continue;
        }
        let push = separation_push(&w.map, grid, &w.units, &w.classes, i);
        if push == V2::ZERO {
            continue;
        }
        // Не быстрее половины шага за тик: сходимость без дрожи и без
        // перескока полосы касания crowd-arrival.
        let cap = crate::upgrade::speed_of(w, owner, class_ix as u16) * dt / 2;
        let len = push.len();
        let d = if len > cap {
            push.scale(cap / len)
        } else {
            push
        };
        // Расталкивание НЕ разворачивает: юнит смотрит туда, куда шёл, а не
        // туда, куда его подвинул сосед.
        w.units[i].pos = try_move(&w.map, pos, d, w.classes[class_ix].locomotion());
    }
}

/// Суммарный вектор расталкивания юнита i от перекрывающихся соседей из 3×3
/// тайлов; рассмотренные соседи ограничены MAX_SEP_NEIGHBORS.
fn separation_push(map: &Map, grid: &Grid, units: &[Unit], classes: &[UnitClass], i: usize) -> V2 {
    let pos = units[i].pos;
    let r_i = classes[units[i].class as usize].radius;
    let (tx, ty) = Map::tile_of(pos);
    let mut push = V2::ZERO;
    let mut seen = 0u32;
    'scan: for dy in -1..=1 {
        for dx in -1..=1 {
            for j in grid.iter_tile(map, tx + dx, ty + dy) {
                let j = j as usize;
                if j == i {
                    continue;
                }
                let o = &units[j];
                if !o.alive {
                    continue;
                }
                seen += 1;
                if seen > MAX_SEP_NEIGHBORS {
                    break 'scan;
                }
                let rr = r_i + classes[o.class as usize].radius;
                let delta = pos - o.pos;
                let d2 = delta.len_sq();
                if d2 >= rr * rr {
                    continue;
                }
                if d2 == Fx::ZERO {
                    // Точки совпали: детерминированная ось по паре индексов.
                    let half = rr / 2;
                    let sign = if i > j { half } else { -half };
                    push = push + V2::new(sign, Fx::ZERO);
                } else {
                    // Нормальная компонента — половина перекрытия — плюс
                    // тангенциальная (четверть, знак по чётности пары
                    // индексов): колонна «гуськом» без неё не расползается
                    // вбок (в очереди контакт строго продольный), юниты
                    // обтекают вставших, и толпа пакуется в компактный ком,
                    // а не в длинную замёрзшую цепочку.
                    let dist = fx_sqrt(d2);
                    let kn = (rr - dist) / 2 / dist;
                    let kt = (rr - dist) / 4 / dist;
                    let tangent = if (i + j).is_multiple_of(2) {
                        V2::new(-delta.y, delta.x)
                    } else {
                        V2::new(delta.y, -delta.x)
                    };
                    push = push + delta.scale(kn) + tangent.scale(kt);
                }
            }
        }
    }
    push
}

/// Направление отхода стойки RUNAWAY: ЕДИНИЧНЫЙ вектор ОТ ближайшего врага,
/// оказавшегося ближе `minattackradius` (`_unit_DoRunAway`, тело unit.script:7184+, вызов из гейтованного поиска :7368,
/// 7199 — `_misc_GetPositionOnLine(я, враг, −deltadst)`). None — врага в
/// радиусе нет, отход не нужен.
///
/// Ближайшего врага ищем по решётке в коробке `minattackradius` тайлов вокруг
/// своей клетки; выбор — минимум по `(dist², индекс)`, детерминированно. Так
/// мортира (`minattackradius` ≈ 23.4 тайла) уходит от рукопашников, а обычный
/// стрелок (7.5) — от подошедших вплотную.
fn runaway_dir(w: &World, grid: &Grid, i: usize) -> Option<V2> {
    let minr = w.classes[w.units[i].class as usize].min_attack_radius();
    if minr <= Fx::ZERO {
        return None; // нет мёртвой зоны — не от чего отходить
    }
    let my_pos = w.units[i].pos;
    let my_owner = w.units[i].owner;
    // Мирное время территориально ровно так же, как поиск боевой цели
    // (`_misc_IsCorrectScanCellOwner`): на чужой земле юнит не видит врага, а
    // значит и не отходит от него. Отход — следствие ЗАМЕЧЕННОГО врага
    // (`_unit_DoRunAway` зовётся из _unit_DoSearchVictim, вызов unit.script:7368, гейт ячейки :7250), поэтому гейт
    // тот же и стои́т в тех же двух местах: своя ячейка и ячейка кандидата.
    let peace = w.peace_mode();
    if peace && !w.peace_cell_ok(my_owner, my_pos) {
        return None;
    }
    let (cx, cy) = Map::tile_of(my_pos);
    let rad = minr.ceil().to_num::<i32>();
    let minr2 = minr * minr;
    let mut best: Option<(Fx, u32)> = None;
    for ty in (cy - rad)..=(cy + rad) {
        for tx in (cx - rad)..=(cx + rad) {
            for j in grid.iter_tile(&w.map, tx, ty) {
                let jj = j as usize;
                if jj == i {
                    continue;
                }
                let o = &w.units[jj];
                if !o.is_playable() || !w.is_enemy(my_owner, o.owner) {
                    continue;
                }
                let d2 = (o.pos - my_pos).len_sq();
                if d2 > minr2 {
                    continue;
                }
                if peace && !w.peace_cell_ok(my_owner, o.pos) {
                    continue;
                }
                if best.is_none_or(|(bd, bj)| (d2, j) < (bd, bj)) {
                    best = Some((d2, j));
                }
            }
        }
    }
    let (_, j) = best?;
    let away = my_pos - w.units[j as usize].pos;
    if away == V2::ZERO {
        // Враг ровно на юните: у оригинала случайное смещение
        // (`_misc_GetPositionOnLine` при нулевом векторе, misc.script:1704-1719);
        // ГПСЧ не трогаем — детерминированный курс по чётности пары индексов.
        let sign = if (i + j as usize).is_multiple_of(2) {
            Fx::ONE
        } else {
            -Fx::ONE
        };
        return Some(V2::new(sign, Fx::ZERO));
    }
    Some(away.norm())
}

/// Сдвинуть юнита и развернуть его ЛИЦОМ ПО ХОДУ.
///
/// Разворот здесь МГНОВЕННЫЙ, и это осознанное упрощение: у оригинала корпус
/// доворачивается тем же шагом `rotatespeed*2.225`, что и при наведении
/// (`units/unit.inc/ontagstates.inc:530`), то есть юнит сначала крутится, а
/// потом идёт. Полноценные развороты — отдельная запись `sim.object-direction`;
/// здесь важно другое: направление обязано быть ОСМЫСЛЕННЫМ к моменту, когда
/// орудие доедет до позиции и начнёт наводиться, иначе доворот считался бы от
/// направления рождения.
fn step_unit(w: &mut World, i: usize, pos: V2, d: V2) {
    let cl = &w.classes[w.units[i].class as usize];
    let (loco, water) = (cl.locomotion(), cl.is_water());
    // Шаг поворота — из `objbase` ВЛАДЕЛЬЦА: тот же `speedperc` правит и
    // `TurnStepInterval` (`unit.inc/initial.inc:235-236`).
    let turn = if water {
        let (owner, class) = (w.units[i].owner, w.units[i].class);
        crate::upgrade::move_turn_step_of(w, owner, class)
    } else {
        Fx::ZERO
    };
    let to = try_move(&w.map, pos, d, loco);
    let delta = to - pos;
    if delta == V2::ZERO {
        w.units[i].pos = to;
        return;
    }
    if water {
        // КОРПУС корабля доворачивается постепенно: `TrackPointTurnStep` цикла
        // ходьбы за шаг `TurnStepInterval = 50` мс (`refunit.prop:191`) — ровно
        // наш тик, поэтому пересчёта нет ([`UnitClass::move_turn_step`],
        // `refspeed.acl`: галера 4.45 °/тик, рыбацкая лодка 1.1125). Порог
        // «довернулся» — `CIEpsilonAngle = 4` (`unit.inc/initial.inc:36`), это
        // угловая точность мувера, а не прицела (`refunit.prop:192`, 10°).
        //
        // РАСХОЖДЕНИЕ, названное в `docs/design/nk81-naval.md` §4: у оригинала
        // корпус и траектория связаны — корабль описывает циркуляцию. Дуга
        // считается движком, из скриптов не выводится и угадана быть не может
        // (кирпич прямо запрещает), поэтому у нас поворачивается только
        // корпус, а идёт корабль по направлению приказа.
        let (facing, _) =
            crate::rotate::step_toward(w.units[i].facing, delta, turn, ci_eps_angle());
        w.units[i].facing = facing;
    } else {
        w.units[i].facing = delta.norm();
    }
    w.units[i].pos = to;
}

/// `CIEpsilonAngle = 4` (`units/unit.inc/initial.inc:36`) — с какой угловой
/// точностью мувер считает объект повёрнутым по ходу.
fn ci_eps_angle() -> Fx {
    Fx::from_num(4)
}

/// На дальнем марше одна колонна проходит одни и те же блоки карты.
/// Проверяем целиком лишь встреченные блоки, каждый не более раза за проход.
/// В занятом блоке проверяем только препятствия, без повторного прохода
/// по всем полуклеткам от начала маршрута.
fn march_clear(map: &Map, blocks: &mut Vec<Option<u64>>, from: V2, to: V2) -> bool {
    const SIDE: i32 = 8;
    let (x, y) = crate::map::half_cell_of(from);
    let (tx, ty) = crate::map::half_cell_of(to);
    let (w, h) = (map.half_width(), map.half_height());
    if (x.abs_diff(tx).max(y.abs_diff(ty)) >= (SIDE * 2) as u32)
        && map.half_idx(x, y).is_some()
        && map.half_idx(tx, ty).is_some()
    {
        let stride = (w as usize).div_ceil(SIDE as usize);
        if blocks.is_empty() {
            blocks.resize(stride * (h as usize).div_ceil(SIDE as usize), None);
        }
        let mut blocked = |bx: i32, by: i32| {
            let slot = &mut blocks[by as usize * stride + bx as usize];
            let (left, top) = (bx * SIDE, by * SIDE);
            let mut cells = *slot.get_or_insert_with(|| {
                let mut mask = 0;
                for j in top..h.min(top + SIDE) {
                    for i in left..w.min(left + SIDE) {
                        if map.blocked_half(i, j) {
                            mask |= 1 << ((j - top) * SIDE + i - left);
                        }
                    }
                }
                mask
            });
            while cells != 0 {
                let bit = cells.trailing_zeros() as i32;
                cells &= cells - 1;
                let (i, j) = (left + bit % SIDE, top + bit / SIDE);
                if (i, j) != (x, y)
                    && (x.min(tx)..=x.max(tx)).contains(&i)
                    && (y.min(ty)..=y.max(ty)).contains(&j)
                    && crosses_cell(from, to, i, j)
                {
                    return true;
                }
            }
            false
        };
        // Точный обход исключает стартовую полуклетку, но другие клетки
        // её блока могут лежать на пути. Проверяем этот блок отдельно.
        return !blocked(x / SIDE, y / SIDE) && clear_segment::<SIDE>(from, to, blocked);
    }
    clear_land_segment(map, from, to)
}

/// Клетка уже внутри прямоугольника концов. Интервалы прохождения по
/// обеим осям должны пересекаться. Равенство включает обе стороны угла,
/// как в clear_segment. Для осевого хода достаточно проверки диапазона.
fn crosses_cell(from: V2, to: V2, x: i32, y: i32) -> bool {
    let cell = Fx::ONE.to_bits() / i64::from(crate::map::HALF_PER_TILE);
    let entry = |a: Fx, b: Fx, index: i32| {
        let edge = i64::from(index) * cell;
        if b >= a {
            edge - a.to_bits()
        } else {
            a.to_bits() - (edge + cell)
        }
    };
    let dx = i128::from((to.x - from.x).abs().to_bits());
    let dy = i128::from((to.y - from.y).abs().to_bits());
    let start_x = i128::from(entry(from.x, to.x, x)) * dy;
    let start_y = i128::from(entry(from.y, to.y, y)) * dx;
    start_x <= start_y + i128::from(cell) * dx && start_y <= start_x + i128::from(cell) * dy
}

fn clear_land_segment(map: &Map, from: V2, to: V2) -> bool {
    clear_segment::<1>(from, to, |x, y| map.blocked_half(x, y))
}

/// Обход пересечённых квадратов со стороной SIDE полуклеток. Сравниваем времена
/// пересечения границ по X и Y общим числителем без деления и округления.
/// В углу проверяем обе боковые клетки, как в `move_allowed`.
fn clear_segment<const SIDE: i32>(
    from: V2,
    to: V2,
    mut blocked: impl FnMut(i32, i32) -> bool,
) -> bool {
    let square = |p| {
        let (x, y) = crate::map::half_cell_of(p);
        (x.div_euclid(SIDE), y.div_euclid(SIDE))
    };
    let (mut x, mut y) = square(from);
    let (tx, ty) = square(to);
    let sx = (tx - x).signum();
    let sy = (ty - y).signum();
    let cell = Fx::ONE.to_bits() / i64::from(crate::map::HALF_PER_TILE) * i64::from(SIDE);
    let gap = |v: Fx, step| {
        let offset = v.to_bits().rem_euclid(cell);
        i128::from(if step > 0 { cell - offset } else { offset })
    };
    let dx = i128::from((to.x - from.x).abs().to_bits());
    let dy = i128::from((to.y - from.y).abs().to_bits());
    let mut error = gap(from.x, sx) * dy - gap(from.y, sy) * dx;
    let step_x = i128::from(cell) * dy;
    let step_y = i128::from(cell) * dx;
    while (x, y) != (tx, ty) {
        let cross_x = x != tx && (y == ty || error <= 0);
        let cross_y = y != ty && (x == tx || error >= 0);
        if cross_x && cross_y && (blocked(x + sx, y) || blocked(x, y + sy)) {
            return false;
        }
        if cross_x {
            x += sx;
            error += step_x;
        }
        if cross_y {
            y += sy;
            error -= step_y;
        }
        if blocked(x, y) {
            return false;
        }
    }
    true
}

#[test]
fn distant_slot_replacement_respects_reservations_and_the_fighters_component() {
    use crate::map::{half_cell_center, half_cell_of, TAG_BUILDING, TAG_TERRAIN};
    use crate::scenario::{m1_classes, CLASS_PIKEMAN};
    use crate::snapshot::{load, save, state_hash};

    for attack in [false, true] {
        for sealed in [false, true] {
            let mut map = Map::open(64, 32);
            let isolated = half_cell_center(80, 30);
            let field = half_cell_center(120, 30);
            for (x, y) in [(79, 30), (81, 30), (80, 29), (80, 31)] {
                map.set_tag_both(x, y, TAG_TERRAIN);
            }
            // За зданием лежат якорь и два из четырёх равных кандидатов.
            for y in 0..map.half_height() {
                map.set_tag_both(if sealed { 60 } else { 80 }, y, TAG_BUILDING);
            }
            map.set_tag_both(80, 30, 0);
            let mut w = World::new(3, map, m1_classes());
            let occupied = half_cell_center(79, 29);
            for (i, goal) in [isolated, isolated, occupied, isolated]
                .into_iter()
                .enumerate()
            {
                let id = w.spawn(0, CLASS_PIKEMAN, half_cell_center(10, 22 + 3 * i as i32));
                w.unit_mut(id).unwrap().order = Order::Move {
                    goal,
                    field: if i == 3 { isolated } else { field },
                    loose_slot: i != 3,
                    attack,
                    arrived: false,
                    dir: V2::ZERO,
                    landing: false,
                    runaway: false,
                };
            }
            let mut restored = load(&save(&w).unwrap()).unwrap();
            w.step(&[]);
            restored.step(&[]);
            assert_eq!(state_hash(&w), state_hash(&restored));
            assert!(matches!(w.units[3].order, Order::Move { goal, .. } if goal == isolated));
            if sealed {
                assert_eq!(w.units[0].order, Order::Idle);
                assert_eq!(w.units[1].order, Order::Idle);
                continue;
            }
            for (i, expected) in [(79, 31), (78, 30), (79, 29)].into_iter().enumerate() {
                let Order::Move {
                    goal,
                    attack: search,
                    ..
                } = w.units[i].order
                else {
                    panic!("lost move {i}");
                };
                assert_eq!(half_cell_of(goal), expected);
                assert_eq!(search, attack);
            }
            restored = load(&save(&w).unwrap()).unwrap();
            for _ in 0..5 {
                w.step(&[]);
                restored.step(&[]);
                assert_eq!(state_hash(&w), state_hash(&restored));
            }
            assert_eq!(w.units[3].order, Order::Idle);
        }
    }
}

#[test]
fn endpoint_removal_uses_strict_distances_and_distinguishes_empty_requests() {
    let mut w = World::new(1, Map::open(16, 8), crate::scenario::m1_classes());
    let start = Map::tile_center(4, 4);
    let id = w.spawn(0, 0, start);
    let u = w.unit_mut(id).unwrap();
    let next = Order::AttackPoint { point: start };
    let epsilon = Fx::ONE / 4;
    for distance in [epsilon / 2, epsilon, epsilon * 2] {
        let end = start + V2::new(distance, Fx::ZERO);
        for move_order in [false, true] {
            let head = if move_order {
                Order::Move {
                    field: end,
                    goal: end,
                    loose_slot: false,
                    arrived: false,
                    attack: false,
                    dir: V2::ZERO,
                    landing: false,
                    runaway: false,
                }
            } else {
                Order::AttackPoint { point: end }
            };
            u.order = head;
            u.queue = vec![next];
            u.track_end = Some(end);
            no_route(u, end);
            if distance > epsilon || (distance < epsilon && move_order) {
                assert_eq!(u.order, next);
                assert!(u.queue.is_empty());
            } else {
                assert_eq!(u.order, head);
                assert_eq!(u.queue, [next]);
            }
            assert_eq!(u.track_end, None);
            // Пустой ответ на новый запрос вызывает Stop даже при равенстве.
            u.order = head;
            u.queue = vec![next];
            no_route(u, end);
            assert_eq!(u.order, Order::Idle);
            assert!(u.queue.is_empty());
        }
    }
}

#[test]
fn region_check_requires_walking_and_a_known_accepted_endpoint() {
    let mut map = Map::open(16, 8);
    for y in 0..8 {
        map.set_blocked(8, y, true);
    }
    let mut w = World::new(1, map, crate::scenario::m1_classes());
    let start = Map::tile_center(4, 4);
    let end = Map::tile_center(12, 4);
    let wall = Map::tile_center(8, 4);
    assert_ne!(w.region_at(start), w.region_at(end));
    assert_eq!(w.region_at(wall), None);
    let id = w.spawn(0, 0, start);
    for (walking, track_end, goal, stopped) in [
        (true, None, end, false),
        (false, Some(end), end, false),
        (true, Some(wall), end, false),
        (true, Some(start), end, false),
        (true, Some(end), start, true),
    ] {
        let u = w.unit_mut(id).unwrap();
        u.order = Order::Move {
            field: goal,
            goal,
            loose_slot: false,
            arrived: false,
            attack: false,
            dir: V2::ZERO,
            landing: false,
            runaway: false,
        };
        u.queue = vec![Order::AttackPoint { point: start }];
        u.walking = walking;
        u.track_end = track_end;
        u.progress_tick = 0;
        u.sm_ticks = 1;
        stop_unreachable_pass(&mut w);
        let u = w.unit(id).unwrap();
        assert_eq!(u.order == Order::Idle, stopped);
        assert_eq!(u.queue.is_empty(), stopped);
    }
}

#[test]
fn route_requests_distinguish_waiting_lost_and_empty_paths_for_each_order() {
    use crate::economy::{GatherPhase, RES_WOOD};
    use crate::scenario::{m1_classes, m1_store_class};

    let mut map = Map::open(64, 64);
    for y in 0..=30 {
        map.set_blocked(12, y, true);
    }
    let mut classes = m1_classes();
    classes[1].transport = 1;
    let mut w = World::new(1, map, classes).with_building_classes(vec![m1_store_class()]);
    let start = Map::tile_center(4, 10);
    let goal = Map::tile_center(20, 10);
    let first = w.spawn(0, 0, Map::tile_center(4, 8));
    let id = w.spawn(0, 0, start);
    let target = w.spawn(0, 0, goal);
    let transport = w.spawn(0, 1, goal);
    let building = w.place_building(0, 0, Map::tile_center(24, 10)).unwrap();
    let node = w.spawn_resource_node(RES_WOOD, goal, 1000);
    let guard = |target| Order::Guard {
        target,
        goal,
        moving: true,
    };
    let gather = |phase| Order::Gather {
        node,
        point: goal,
        kind: RES_WOOD,
        phase,
        cooldown: 0,
        goal,
        stop: false,
        hitting: false,
        stand: 0,
    };
    let build = |repair| Order::Build {
        target: building,
        point: 0,
        goal,
        cooldown: 0,
        working: false,
        repair,
    };
    let orders = [
        (
            Order::Move {
                field: goal,
                goal,
                loose_slot: false,
                arrived: false,
                attack: false,
                dir: V2::ZERO,
                landing: false,
                runaway: false,
            },
            true,
        ),
        (guard(Target::Unit(target)), true),
        (guard(Target::Unit(transport)), false),
        (guard(Target::Building(building)), false),
        (Order::AttackPoint { point: goal }, true),
        (build(false), false),
        (build(true), false),
        (gather(GatherPhase::ToNode), false),
        (
            gather(GatherPhase::ToStore {
                store: Some(building),
            }),
            false,
        ),
        (
            Order::GoInside {
                target: building,
                goal,
                index: crate::mine::NO_CORRIDOR,
                entry_latched: None,
            },
            false,
        ),
        (
            Order::GoTransport {
                target: transport,
                goal,
                index: crate::mine::NO_CORRIDOR,
            },
            false,
        ),
    ];
    let next = Order::AttackPoint { point: start };
    for (order, checks_region) in orders {
        let mut scene = w.clone();
        scene.unit_mut(first).unwrap().order = Order::AttackPoint {
            point: Map::tile_center(20, 8),
        };
        let u = scene.unit_mut(id).unwrap();
        u.order = order;
        u.queue = vec![next];
        u.progress_tick = 0;
        u.sm_ticks = 1;
        run(&mut scene);
        let u = scene.unit(id).unwrap();
        assert_eq!(u.pos, start, "{order:?}");
        assert_eq!(u.track_end, None, "{order:?}");
        assert_eq!(u.queue, [next], "{order:?}");
        assert_ne!(u.order, Order::Idle);
        run(&mut scene);
        let u = scene.unit(id).unwrap();
        assert_eq!(u.track_end, Some(goal), "{order:?}");
        assert_ne!(u.pos, start, "{order:?}");

        for y in 31..64 {
            scene.map.set_blocked(12, y, true);
        }
        scene.scratch.flow.clear();
        scene.scratch.topology.invalidate();
        let mut regional = scene.clone();
        let u = regional.unit_mut(id).unwrap();
        u.walking = true;
        stop_unreachable_pass(&mut regional);
        assert_eq!(
            regional.unit(id).unwrap().order == Order::Idle,
            checks_region,
            "{order:?}"
        );
        // Потеря пути вне такта сверки снимает только голову.
        scene.unit_mut(first).unwrap().order = Order::Idle;
        scene.unit_mut(id).unwrap().sm_ticks = 0;
        run(&mut scene);
        assert_eq!(scene.unit(id).unwrap().order, next, "{order:?}");
        let u = scene.unit_mut(id).unwrap();
        u.order = order;
        u.queue = vec![next];
        run(&mut scene);
        let u = scene.unit(id).unwrap();
        assert_eq!(u.order, Order::Idle, "{order:?}");
        assert!(u.queue.is_empty());
    }
}

#[test]
fn chase_projection_keeps_the_region_after_avoiding_a_building() {
    let mut map = Map::open(12, 12);
    for y in 0..map.half_height() {
        map.add_occupancy_tagged(8, y, 1, true);
    }
    for y in 5..=11 {
        for x in 5..=7 {
            map.add_occupancy(x, y, 1);
        }
    }
    let mut w = World::new(1, map, crate::scenario::m1_classes());
    let from = crate::map::half_cell_center(2, 8);
    let target_pos = crate::map::half_cell_center(10, 8);
    let unit = w.spawn(0, crate::scenario::CLASS_PIKEMAN, from);
    let target = w.spawn(1, crate::scenario::CLASS_PIKEMAN, target_pos);
    w.scratch.topology.ensure(&w.map);
    let topo = &w.scratch.topology;
    let region = topo.region_at(from).unwrap();
    let projected = topo.position_in_region(target_pos, region, 7).unwrap();
    assert!(w.map.blocked_at(projected));
    let wrong = w.map.nearest_free(projected, FREE_SEARCH_R).unwrap();
    assert_ne!(topo.region_at(wrong), Some(region));
    let goal = chase_destination(
        &w,
        topo,
        unit.index as usize,
        target.into(),
        target_pos,
        Fx::from_num(15) / 8,
    )
    .unwrap();
    assert_eq!(topo.region_at(goal), Some(region));
    assert!(clear_land_segment(&w.map, from, goal));
}

#[test]
fn march_blocks_match_half_cell_trace() {
    use crate::snapshot::{load, save};

    // Последние блоки неполные. В углу (16,16) касаемся двух боковых
    // клеток на границе четырёх блоков. Проверяем и постановку, и снятие.
    let mut w = World::new(7, Map::open(59, 45), Vec::new());
    let a = V2::from_int(0, 0);
    let b = V2::from_int(40, 40);
    for (x, y, wall) in [(31, 32, true), (32, 31, false)] {
        for delta in [1, -1] {
            w.map.add_occupancy_tagged(x, y, delta, wall);
            let restored = load(&save(&w).unwrap()).unwrap();
            for map in [&w.map, &restored.map] {
                let mut blocks = Vec::new();
                assert_eq!(march_clear(map, &mut blocks, a, b), delta == -1);
                assert_eq!(march_clear(map, &mut blocks, b, a), delta == -1);
            }
        }
    }

    let mut rng = crate::rng::Rng::new(146);
    for _ in 0..16 {
        let mut blocks = Vec::new();
        w.map
            .set_blocked(rng.range(59) as i32, rng.range(45) as i32, true);
        // Координаты с четвертью тайла включают и границы, и точки за картой.
        for _ in 0..256 {
            let mut point = || {
                V2::new(
                    Fx::from_num(rng.range(240) as i32 - 2) / 4,
                    Fx::from_num(rng.range(184) as i32 - 2) / 4,
                )
            };
            let (from, to) = (point(), point());
            assert_eq!(
                march_clear(&w.map, &mut blocks, from, to),
                clear_land_segment(&w.map, from, to),
                "{from:?} → {to:?}"
            );
        }
    }
}

#[test]
fn march_block_crossings_match_exact_trace_on_edges_and_axes() {
    let mut map = Map::open(12, 12);
    for (x, y) in [(7, 8), (8, 7), (15, 15), (23, 23), (0, 0)] {
        map.set_tag_both(x, y, crate::map::TAG_TERRAIN);
        let mut blocks = Vec::new();
        let points = [0, 1, 15, 16, 17, 31, 32, 33, 46, 47];
        let point = |x, y| V2::new(Fx::from_num(x) / 4, Fx::from_num(y) / 4);
        for x in points {
            for y in points {
                for tx in points {
                    for ty in points {
                        let (a, b) = (point(x, y), point(tx, ty));
                        assert_eq!(
                            march_clear(&map, &mut blocks, a, b),
                            clear_land_segment(&map, a, b),
                            "{a:?} → {b:?} obstacle ({x},{y})"
                        );
                    }
                }
            }
        }
        map.set_tag_both(x, y, crate::map::TAG_NONE);
    }
}

#[test]
fn land_segment_checks_edges_and_both_sides_of_a_corner() {
    let mut map = Map::open(8, 8);
    let start = Map::tile_center(1, 1);
    let end = Map::tile_center(5, 5);
    let check = |map: &Map, a, b, clear| {
        assert_eq!(clear_land_segment(map, a, b), clear);
        assert_eq!(clear_land_segment(map, b, a), clear);
    };
    check(&map, start, end, true);
    for (x, y) in [(3, 2), (2, 3), (3, 3)] {
        map.set_blocked(x, y, true);
        check(&map, start, end, false);
        map.set_blocked(x, y, false);
    }
    map.set_blocked(3, 3, true);
    // На границе тайла полуклетка определяется через floor.
    check(&map, V2::from_int(3, 2), V2::from_int(3, 6), false);
    check(&map, V2::from_int(4, 2), V2::from_int(4, 6), true);
    check(&map, V2::from_int(2, 3), V2::from_int(6, 3), false);
    check(&map, V2::from_int(2, 4), V2::from_int(6, 4), true);
    check(&map, V2::from_int(1, 2), V2::from_int(6, 4), false);
}

/// Переместить точку на d: полный сдвиг, иначе скольжение вдоль одной из
/// осей (сначала бо́льшая компонента), иначе остаёмся на месте.
fn try_move(map: &Map, pos: V2, d: V2, loco: Locomotion) -> V2 {
    let full = map.clamp(pos + d);
    if move_allowed(map, pos, full, loco) {
        return full;
    }
    let (a, b) = if d.x.abs() >= d.y.abs() {
        (V2::new(d.x, Fx::ZERO), V2::new(Fx::ZERO, d.y))
    } else {
        (V2::new(Fx::ZERO, d.y), V2::new(d.x, Fx::ZERO))
    };
    let slide = map.clamp(pos + a);
    if move_allowed(map, pos, slide, loco) {
        return slide;
    }
    let slide = map.clamp(pos + b);
    if move_allowed(map, pos, slide, loco) {
        return slide;
    }
    pos
}

/// Разрешён ли сдвиг from → to: ПОЛУКЛЕТКА назначения свободна, а
/// диагональная смена клетки не срезает угол заблокированной (симметрично
/// правилу поиска во flow field). Полуклетка, а не тайл: решётка коллизий у
/// оригинала полутайловая (см. [`crate::map`], пакет Ф1).
fn move_allowed(map: &Map, from: V2, to: V2, loco: Locomotion) -> bool {
    let (fx0, fy0) = crate::map::half_cell_of(from);
    let (tx, ty) = crate::map::half_cell_of(to);
    // Сдвиг ВНУТРИ своей полуклетки проходимости не меняет и разрешён всегда.
    //
    // Наблюдаемо это только у объекта, который СТОИТ в непроходимой для себя
    // клетке, — то есть у корабля на берегу: сухопутного из такой клетки
    // выталкивает [`unstick_pass`] в начале той же фазы, а корабль оттуда
    // выбирается сам, ветка «уплыть на воду» ([`crate::naval::run`]). Без
    // этой строки он не мог бы даже подползти к кромке своей клетки: любой
    // шаг отвергался бы по НАЗНАЧЕНИЮ, хотя объект уже стои́т ровно там.
    if (tx, ty) == (fx0, fy0) {
        return true;
    }
    if map.blocked_half_loco(tx, ty, loco) {
        return false;
    }
    if tx != fx0
        && ty != fy0
        && (map.blocked_half_loco(tx, fy0, loco) || map.blocked_half_loco(fx0, ty, loco))
    {
        return false;
    }
    true
}
