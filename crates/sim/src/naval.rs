//! Море: точка воды порта, стапель и «уплыть на воду».
//!
//! Первый слой кирпича N-K81 по спеке `docs/spec/naval.md` (§3-§5). Десант
//! (§6), морской бой (§7) и гибель корабля (§8) в этот слой НЕ входят —
//! отдельный кирпич.
//!
//! # Что здесь есть
//!
//! * [`port_resource_point`] — `_misc_GetPortResourcePoint` (misc.script:
//!   4506-4636): луч из 72, шаг 5°, дистанция 3..11 тайлов, минимум не меньше
//!   7.5. Ею проверяется место под порт ([`crate::World::check_site`]), в ней
//!   же корабль спускается на воду ([`crate::production::exit_point`]);
//! * [`port_place_is_free`] — `GetPortPlaceIsFree`
//!   (building.inc/doprogressorders.inc:16-49), гейт СТАРТА единицы у верфи;
//! * [`random_water_position`] — `_unit_GetRandomWaterPosition`
//!   (unit.script:11962-11989): двадцать бросков угла;
//! * [`run`] — ветка «корабль не на воде ищет воду»
//!   (units/unit.inc/nothing.inc:566-584), фаза тика перед движением;
//! * [`ship_dummy_stage`] — номер визуальной стадии каркаса на стапеле
//!   (`ProgressShipDummy`, doprogressorders.inc:82-94); ядром не читается,
//!   нужен клиенту.
//!
//! # Чего здесь НЕТ и почему
//!
//! * **Каркаса корабля как ОБЪЕКТА.** Оригинал на старте заказа создаёт в
//!   точке воды копию корабля с флагом `gbool_unit_isshipdummy`
//!   (`CreateShipDummy`, doprogressorders.inc:96-117), у которой `bbuilt =
//!   False`, `Movable = False`, нет приказов и нет места в счётчиках игрока
//!   (unit.inc/initial.inc:225-226, :258-290). Наблюдаемого в СИМУЛЯЦИИ у
//!   такого объекта не остаётся ничего: он не ходит, не стреляет, не считается
//!   и даже сам себя не ищет — вся его роль визуальная (четыре меша стадии и
//!   крен −45°, `gc_obj_shipcontructrollangle`, dmscript.global:117). Поэтому
//!   у нас стадия — ФУНКЦИЯ прогресса заказа ([`ship_dummy_stage`]), а не
//!   запись в `World`: лишнее поле снапшота без единого читателя в ядре
//!   запрещено правилом 4 CLAUDE.md. Следствие, названное расхождением:
//!   `_unit_RemoveShipDummy` (unit.script:5619-5648) у нас пуст — убирать
//!   нечего.
//! * **Кеша `bui`.** У оригинала найденная точка воды один раз запоминается
//!   дочерним объектом `misc/bui` (misc.script:4509-4517,
//!   building.inc/initial.inc:233-244), дальше поиск не повторяется. На
//!   статичной карте кеш наблюдаемо ничего не меняет — мы ищем заново каждый
//!   раз, а результат тот же (карта воды после генерации не меняется).

use crate::building::USAGE_PORT;
use crate::fx::{Fx, V2};
use crate::map::{Layer, Map, TAG_WATER};
use crate::world::{Order, World};

/// `cPresiseCalc = 72` (misc.script:4533) — сколько лучей перебирает точный
/// поиск точки воды. `bPrecise = True` во ВСЕХ морских вызовах, поэтому
/// быстрая ветка на 16 лучей (`cFastCalc`, misc.script:4579) не переносится.
const PORT_RAYS: i32 = 72;

/// `minDist := 9; if bPrecise then minDist := minDist-6` (misc.script:4527,
/// 4532) — ближняя граница перебора, тайлы.
const PORT_MIN_DIST: i32 = 3;

/// `maxDist := 11` (misc.script:4528) — дальняя граница, она же дистанция
/// пробного луча.
const PORT_MAX_DIST: i32 = 11;

/// `cCollisionRad = 1` (misc.script:4538) — радиус чтения тега, полуклетки.
const PORT_COLLISION_RAD: i32 = 1;

/// Угол между соседними лучами: `360/tries` = 5° (misc.script:4539) — он же
/// множитель итогового угла `minIndex*5` (misc.script:4625).
const PORT_RAY_STEP_DEG: i64 = 5;

/// Штраф лучу: `fDistance[i] := fDistance[i]*1.1` (misc.script:4556-4561).
///
/// # Странность оригинала, перенесённая как есть
///
/// Границы `case` посчитаны не от ШАГА луча, а от УГЛА этого же луча:
/// `case i of 84/angle..96/angle`, где `angle = i*(360/tries) = 5i`
/// (misc.script:4539, 4557). По замыслу это были бы «оси ±6°»
/// (84..96 = 90±6 делить на шаг 5), но написано другое, и попадает в диапазон
/// не то, что задумано: условие `i >= lo/(5i)` при `i > 0` равносильно
/// `5i² >= lo`, то есть проверяется КВАДРАТ индекса.
///
/// Считаем ровно это, целыми: `5i²` в одном из пяти диапазонов оригинала.
/// Штраф достаётся лучам i = 1 (5°) и i = 6 (30°) — и никаким другим; ни один
/// из осевых (0/18/36/54) в него не попадает.
///
/// `i = 0` исключён отдельно: у него `angle = 0`, и все границы — деление на
/// ноль (`0/0` даёт NaN, `84/0` — бесконечность), то есть ни одно сравнение
/// не истинно.
///
/// # Допущение и его цена
///
/// Вывод «штрафуются ровно i = 1 и i = 6» держится на том, что VM сравнивает
/// целое `i` с ДРОБНЫМИ границами как есть. Если же интерпретатор усекает
/// границы `case` до целых (`trunc(84/angle)`), штраф достаётся набору
/// {1, 4, 6, 7, 8} — перебор всех 72 лучей: при i = 4 попадает
/// `84/20..96/20` = `4..4`, при i = 7 — `264/35..276/35` = `7..7`, при i = 8 —
/// `354/40..366/40` = `8..9`. Как устроен `case` с дробными границами, из
/// данных игры не выводится — это поведение VM.
///
/// Цена ошибки маленькая и вся в одном месте: два-пять лучей из 72 получают
/// дистанцию на 10 % больше, то есть проигрывают в минимуме. Наблюдаемо это
/// только на карте, где ПОБЕДИТЕЛЕМ оказался бы именно такой луч, и меняет
/// точку спуска корабля на 5-15° вокруг верфи. Взята прямая, неусекающая
/// трактовка: она буквальнее читает написанное.
fn port_ray_penalised(i: i32) -> bool {
    if i == 0 {
        return false;
    }
    let q = 5 * i * i;
    // misc.script:4557-4561 — пять диапазонов в порядке файла.
    (84..=96).contains(&q)
        || (174..=186).contains(&q)
        || (264..=276).contains(&q)
        || (354..=366).contains(&q)
        || (0..=6).contains(&q)
}

/// `if (minDistance<7.5) then minDistance := 7.5` (misc.script:4626-4627).
fn port_min_result_dist() -> Fx {
    Fx::from_num(15) / 2
}

/// Точка воды порта — `_misc_GetPortResourcePoint(goHnd, x, z, bPrecise = True)`
/// (misc.script:4506-4636), ветка `bPrecise`.
///
/// Возвращает мировую точку, куда порт спускает корабли и у которой стои́т
/// стапель. `None` — воды вокруг нет, порт здесь поставить нельзя
/// (`_misc_CanPlaceBuilding`, misc.script:4665-4670).
///
/// Разбор шагов:
///
/// 1. пробный луч на `maxDist = 11` тайлов; тег читается радиусом 1 полуклетки
///    в слое ЗДАНИЙ (`GetMapCollisionTagInRadius(..., True)`, misc.script:4543);
/// 2. если там вода — идём внутрь по ЦЕЛЫМ `j` от 3 до 10 и берём ПЕРВОЕ
///    водное `j` (misc.script:4546-4565); не нашли — дистанция остаётся 11
///    (`fDistance[i] := maxDist`, :4546);
/// 3. два луча из семидесяти двух получают штраф ×1.1
///    ([`port_ray_penalised`]);
/// 4. побеждает СТРОГИЙ минимум, при равенстве — меньший индекс
///    (misc.script:4568-4574); дистанция поднимается до 7.5, если вышла
///    меньше (:4626-4627).
pub fn port_resource_point(map: &Map, port: V2) -> Option<V2> {
    let mut best: Option<(Fx, i32)> = None;
    for i in 0..PORT_RAYS {
        let angle = Fx::from_num(i64::from(i) * PORT_RAY_STEP_DEG);
        if !water_at(
            map,
            port + crate::rotate::rotate_y(Fx::from_num(PORT_MAX_DIST), angle),
        ) {
            continue;
        }
        let mut dist = Fx::from_num(PORT_MAX_DIST);
        for j in PORT_MIN_DIST..PORT_MAX_DIST {
            if water_at(map, port + crate::rotate::rotate_y(Fx::from_num(j), angle)) {
                dist = Fx::from_num(j);
                if port_ray_penalised(i) {
                    dist = dist * 11 / 10;
                }
                break;
            }
        }
        // `if (fDistance[i]>0) and (fDistance[i]<minDistance)` — строгое
        // меньше, поэтому при равенстве побеждает МЕНЬШИЙ индекс.
        if best.is_none_or(|(bd, _)| dist < bd) {
            best = Some((dist, i));
        }
    }
    let (dist, index) = best?;
    let angle = Fx::from_num(i64::from(index) * PORT_RAY_STEP_DEG);
    let dist = dist.max(port_min_result_dist());
    Some(port + crate::rotate::rotate_y(dist, angle))
}

/// `GetMapCollisionTagInRadius(x, z, 1, True) = gc_collisiontag_water`
/// (misc.script:4543, :4552). Форма «радиуса» — та же, что у постановки
/// зданий ([`crate::building::col_tag_in_radius`]).
fn water_at(map: &Map, p: V2) -> bool {
    let (hx, hz) = crate::map::half_cell_of(p);
    crate::building::col_tag_in_radius(map, hx, hz, PORT_COLLISION_RAD) == TAG_WATER
}

/// `_unit_GetRandomWaterPosition(goHnd, radius, xpos, zpos)`
/// (unit.script:11962-11989): ДВАДЦАТЬ попыток, в каждой угол `random*360` и
/// точка на заданном радиусе.
///
/// Точка принимается, когда выполнены ОБА условия оригинала: тег коллизии в
/// СЛОЕ ЮНИТОВ равен воде (`GetMapCollisionTag(x, z, false)`, :11978) и
/// клетка скан-сетки годится владельцу (`_misc_IsCorrectScanCellOwner`,
/// :11982 — у нас [`World::peace_cell_ok`]).
///
/// Броски ГПСЧ идут В ОБЩЕМ потоке мира и тратятся ровно по числу попыток:
/// успех прерывает цикл (`break`, :11985), неудача съедает все двадцать.
pub fn random_water_position(w: &mut World, from: V2, radius: i32, owner: u8) -> Option<V2> {
    random_water_at_radius(w, from, Fx::from_num(radius), owner)
}

pub(crate) fn random_water_at_radius(w: &mut World, from: V2, radius: Fx, owner: u8) -> Option<V2> {
    for _ in 0..20 {
        let angle = crate::projectile::random_unit(w) * 360;
        let p = from + crate::rotate::rotate_y(radius, angle);
        if w.map.tag_at(p, Layer::Units) == TAG_WATER && w.peace_cell_ok(owner, p) {
            return Some(p);
        }
    }
    None
}

/// `gc_unit_TimeFindBestPosition = 0.1*31 - gc_unit_TimeEpsilon` = 3.075 с
/// (dmscript.global:1476, 1482) плюс личная фаза `uniqrnd` секунды
/// (`gametimewithrnd`, unit.inc/nothing.inc:16, :582) — в тиках, с округлением
/// ВВЕРХ: у оригинала ветка идёт при `gametime > lasttime`, то есть на первом
/// тике строго после срока (та же арифметика, что у [`crate::capture`]).
pub(crate) fn find_best_position_ticks(uniqrnd: Fx) -> u16 {
    let base = Fx::from_num(3075) / 1000;
    ((base + uniqrnd) * i64::from(crate::TICK_RATE))
        .ceil()
        .to_num::<i64>()
        .clamp(1, i64::from(u16::MAX)) as u16
}

/// Начальная фаза `random*gc_unit_TimeFindBestPosition`
/// (units/unit.inc/initial.inc:324). Для сухопутных юнитов адаптация
/// M4-post-melee передаёт uniqrnd, сохраняя порядок бросков при рождении.
pub(crate) fn find_best_position_phase_ticks(r: Fx) -> u16 {
    let period = Fx::from_num(3075) / 1000;
    (r * period * i64::from(crate::TICK_RATE))
        .ceil()
        .to_num::<i64>()
        .clamp(0, i64::from(u16::MAX)) as u16
}

/// Фаза «корабль не на воде ищет воду» — `units/unit.inc/nothing.inc:566-584`.
///
/// ```text
/// if gametime > arg_obj.lasttimebestposition then                    // :567
///    if (GetGameObjectMyTrackPointMovementModeInt = 0)
///       and (media = gc_obj_media_water) then                        // :570
///       collisiontag := GetMapCollisionTag(px, pz, false)             // :573
///       if collisiontag <> gc_collisiontag_water then                 // :574
///          if _unit_GetRandomWaterPosition(myHnd, 5, px, pz)
///             or _unit_GetRandomWaterPosition(myHnd, 15, px, pz) then // :576
///             _unit_OrderMove(myHnd, px, pz, 0, 0, …_runaway, True)   // :578
///    lasttimebestposition := gametimewithrnd + …TimeFindBestPosition  // :582
/// ```
///
/// Место в тике — ПЕРЕД движением и после рождения: у оригинала ветка стои́т
/// последним блоком такта юнита, прямо над `_misc_DoProgressOrders`
/// (`nothing.inc:585`), то есть выданный ею приказ исполняется движком в этом
/// же такте.
///
/// # Что перенесено не буквально
///
/// * **Гейт `TrackPointMovementModeInt = 0`** — это «объект не идёт по
///   трек-поинтам» (`mmNone`, env.inc/initial.inc:27; тот же предикат под
///   именем `bIdle` — control.script:444, unit.script:7255). У нас пути как
///   объекта нет, поэтому предикат читается по приказу и погоне
///   ([`is_on_track`]).
/// * **Режим приказа `runaway`** (`gc_obj_order_move_mode_runaway`,
///   dmscript.global:657) не переносится: у нашего `Order::Move` поля режима
///   нет. Наблюдаемого за ним в оригинале ровно одно — приказ НЕ трогает тег
///   оружия (ветка режима в `miscext.script:628` закомментирована, а
///   `default` ставит `weapon_none`, `:622-623`). Расхождение названо в
///   `docs/design/nk81-naval.md` §5.
pub(crate) fn run(w: &mut World) {
    for i in 0..w.units.len() {
        if !w.units[i].is_playable() {
            continue;
        }
        if !w.classes[w.units[i].class as usize].is_water() {
            continue;
        }
        let left = w.units[i].best_pos_timer.saturating_sub(1);
        w.units[i].best_pos_timer = left;
        if left > 0 {
            continue;
        }
        // Часы переставляются ВСЕГДА, когда срок пришёл, — и когда ветка
        // отработала, и когда её гейты закрыты (`:582` стои́т вне внутренних
        // `if`, но внутри проверки времени).
        w.units[i].best_pos_timer = find_best_position_ticks(w.units[i].uniqrnd);
        if is_on_track(w, i) {
            continue;
        }
        let (pos, owner) = (w.units[i].pos, w.units[i].owner);
        if w.map.tag_at(pos, Layer::Units) == TAG_WATER {
            continue;
        }
        // `or` оригинала ЛЕНИВ: радиус 15 перебирается только если не нашлось
        // на радиусе 5 (units/unit.inc/nothing.inc:576).
        let Some(goal) = random_water_position(w, pos, 5, owner)
            .or_else(|| random_water_position(w, pos, 15, owner))
        else {
            continue;
        };
        let order = Order::Move {
            goal,
            field: goal,
            loose_slot: false,
            attack: false,
            arrived: false,
            // `dirX = dirZ = 0` (nothing.inc:578) — доворот не заказан.
            dir: V2::ZERO,
            landing: false,
            runaway: true,
        };
        // `bDoFirst = True` — приказ встаёт в ГОЛОВУ очереди.
        crate::orders::add(&mut w.units[i], order, false, true);
    }
}

/// «Объект идёт по трек-поинтам» — наш `GetGameObjectMyTrackPointMovementModeInt
/// <> 0`.
///
/// Путь у нас строится каждый тик заново, объекта пути нет, поэтому предикат
/// читается по состоянию: юнит гонится за целью либо исполняет приказ, который
/// его двигает ([`crate::movement`] разбирает ровно эти варианты).
fn is_on_track(w: &World, i: usize) -> bool {
    let u = &w.units[i];
    if u.chase.is_some() {
        return true;
    }
    match u.order {
        Order::Move { arrived, .. } => !arrived,
        Order::Gather { stop, .. } => !stop,
        Order::Build { working, .. } => !working,
        Order::Guard { moving, .. } => moving,
        Order::Fishing { goal, .. } => goal.is_some(),
        Order::GoInside { .. }
        | Order::AttackPoint { .. }
        | Order::LeaveBuilding { .. }
        | Order::GoTransport { .. }
        | Order::LeaveTransport { .. } => true,
        Order::Idle | Order::Attack { .. } | Order::ExitUnits { .. } | Order::PerformUpgrade(_) => {
            false
        }
    }
}

/// `GetPortPlaceIsFree(goHnd)` — building.inc/doprogressorders.inc:16-49.
///
/// Гейт СТАРТА единицы у верфи (`bStart`, то есть `progress = 0`,
/// doprogressorders.inc:139, вызов — :202-203): пока он ложен, заказ висит и прогресс не
/// растёт, а отклика игроку нет вовсе (спека §11.8).
///
/// # Оригинал ведёт себя не так, как задумывал автор
///
/// Тело цикла (`:35-44`) читается так:
///
/// ```text
/// if (orders[0].itype<>move) and (<>attackobj) and (<>attackpoint) then
/// begin
///    if (not GetGameObjectCIMovableByHandle(goHnd)) then continue;   // :37-38
///    if (_unit_GetRandomWaterPosition(objHnd, 4, px, pz)) then
///    _unit_OrderMove(objHnd, px, pz, 0, 0, default, True);           // :40-41
/// end;
/// Result := False;                                                    // :43
/// ```
///
/// `goHnd` — ПОРТ (аргумент функции, `:16`, `:21`), а не найденный корабль;
/// у здания `CIMovable = False` (`ref/refbuilding.prop:106`, порт его не
/// перекрывает — в `eurpor.prop` строки нет, а `SetupCollider`
/// building.inc/initial.inc:75-79 зовётся только для стен, `:384`). Значит
/// `not False = True` и `continue` срабатывает ВСЕГДА, унося с собой и приказ
/// «отойди», и `Result := False`.
///
/// Наблюдаемо это выворачивает механику наизнанку:
///
/// * корабль, стоящий у стапеля БЕЗ приказа, стапель не занимает;
/// * корабль, который в этот момент ИДЁТ или АТАКУЕТ, — занимает;
/// * приказа «отойти от стапеля» (`_unit_GetRandomWaterPosition(objHnd, 4,
///   …)`) не выдаётся никогда, поэтому ГПСЧ здесь не тратится вовсе.
///
/// Переносим как есть (дефолт кирпича — «как оригинал»); спека `naval.md` §4.1
/// и §13.4 описывают ЗАМЫСЕЛ, а не поведение поставки — расхождение вынесено
/// в отчёт и в `docs/design/nk81-naval.md` §3.
pub(crate) fn port_place_is_free(w: &World, bi: usize) -> bool {
    let Some(point) = port_point_of(w, bi) else {
        // `if (_misc_GetPortResourcePoint(...))` ложен — тело не исполняется,
        // `Result` остаётся истинным (doprogressorders.inc:18, :21).
        return true;
    };
    let min_dist = Fx::from_num(PLACE_MIN_DIST);
    for u in &w.units {
        if !u.alive {
            continue;
        }
        // `explmedia = gc_obj_explmedia_ship` (:33) — «взрывается как
        // корабль»; в поставке этот вид взрыва стои́т ровно у водных классов.
        if !w.classes[u.class as usize].is_water() {
            continue;
        }
        // `not bdead and bbuilt` (:33): у нас каркаса-объекта нет вовсе, а
        // всякий живой корабль достроен ([`ship_dummy_stage`]).
        if (u.pos - point).len_sq() >= min_dist * min_dist {
            continue;
        }
        if matches!(
            u.order,
            Order::Move { .. } | Order::Attack { .. } | Order::AttackPoint { .. }
        ) {
            return false;
        }
    }
    true
}

/// `cMinDist = 3` (doprogressorders.inc:19) — радиус вокруг точки воды, в
/// котором ищутся корабли, и порог `VectorDistance < cMinDist` (:33).
const PLACE_MIN_DIST: i32 = 3;

/// Точка воды порта `bi`, если это порт. `None` — здание не верфь либо воды
/// вокруг не нашлось.
pub(crate) fn port_point_of(w: &World, bi: usize) -> Option<V2> {
    let b = w.buildings.get(bi)?;
    let bc = w.building_classes.get(b.class as usize)?;
    if bc.usage != USAGE_PORT {
        return None;
    }
    port_resource_point(&w.map, b.pos())
}

/// Номер визуальной стадии каркаса на стапеле — `stage = floor(progress*4)`
/// (`ProgressShipDummy`, building.inc/doprogressorders.inc:82-94; тег
/// `visual_stage_0..3` раскладывается `case stage of` на `:86-91`, меш
/// `<LODActor><stage+1>.mesh` — unit.inc/ontagstates.inc:951-975).
///
/// `None` — стадии НЕТ, у объекта остаётся `gc_statetag_visual_none`
/// (`:85`): при `progress = 1` оригинал считает `floor(1.0*4) = 4`, и такое
/// значение не попадает ни в одну ветку `case` (`:86-91`). Зажимать четвёрку
/// в тройку нельзя — это была бы лишняя четверть секунды «третьей стадии»
/// там, где оригинал показывает пустой тег.
///
/// Ядро по этому числу не решает ничего: оно для клиента, поэтому и остаётся
/// ФУНКЦИЕЙ очереди верфи, а не полем снапшота (см. док модуля). `need = 0`
/// (класс не нанимается) — стадия 0: прогресса нет вовсе, `floor(0*4) = 0`.
pub fn ship_dummy_stage(progress: u32, need: u32) -> Option<u8> {
    if need == 0 {
        return Some(0);
    }
    match u64::from(progress) * 4 / u64::from(need) {
        s @ 0..=3 => Some(s as u8),
        _ => None,
    }
}

// ---- второй слой (кирпич N-K81b): бортовой залп и гибель ------------------

/// `gc_obj_usage_fisher = 16` (dmscript.global:323) — рыболовный бот: у него
/// нет ни взрыва при гибели (`_unit_DoExplosion`, unit.script:11427), ни звука
/// `deathship` (`ontagstates.inc:568-579`).
pub const USAGE_FISHER: i64 = 16;

/// `cShipDestructCount = 25` (unit.script:11499) — сколько обломков рождает
/// гибель корабля.
pub const SHIP_DESTRUCT_COUNT: u32 = 25;

/// Желаемый курс корпуса для залпа — блок `bshotdirection` из
/// `_unit_TryAttack` (unit.script:8226-8255) и `_unit_TryAttackPoint`
/// (`:7620-7649`, код одинаков):
///
/// ```text
/// sides := число включённых секторов;  anglestep := 360/sides
/// vecangle := _misc_VectorAngle(up, dir_to_target)              // :8245
/// if bshotleftflank  and (vecangle >= 180-anglestep) then angle := angle+90
/// else if bshotrightflank and (vecangle <= 180-anglestep) then angle := angle-90
/// else if bshotback and (|vecangle| < anglestep/2)   then angle := angle+180
/// SetGameObjectSTArrowAngle(angle)
/// ```
///
/// `vecangle` — знаковый угол от курса `u` к направлению на цель `t`: модуль
/// через `cos = u·t`, знак — `y` векторного произведения `VectorCross(u, t)`
/// = `u.z·t.x − u.x·t.z` = `−(u.x·t.y − u.y·t.x)` в наших осях, отрицателен
/// при `y < 0` (`misc.script:5700-5709`). Без `atan2` в Q32.32 сравнения
/// делаются по косинусу ([`angle_ge`], [`angle_le`]).
///
/// **Знак поправки `±90` — по СМЫСЛУ, а не по букве.** Буква скрипта в
/// стандартных осях (угол от +X со знаком по тому же `VectorCross`, поворот
/// `VectorRotateY` = `(cos, −sin)`, [`crate::rotate`]) даёт систему, которая
/// ОСЦИЛЛИРУЕТ: цель прямо по носу (`vecangle = 0`) требует `+90`, первый же
/// шаг доворота уводит её на `vecangle < 0`, и требование меняется на `−90`
/// — корабль дёргается у курса на цель и на траверз не выходит никогда. В
/// поставке фрегаты бьют бортом (спека §13 п. 6), значит внутри движка знаки
/// `VectorCross`/`VectorRotateY` разведены, и сходящееся чтение одно: борт
/// `bshotleftflank` (`vecangle >= 180 − anglestep`) — курс, при котором цель
/// ОСТАЁТСЯ на `+90` (`(−t.y, t.x)`, поворот против часовой в наших осях),
/// борт `bshotrightflank` — цель на `−90` (`(t.y, −t.x)`); `+180` знака не
/// имеет (`−t`). У фрегата (оба борта, `anglestep = 180`) цель на траверзе
/// доворота не требует, по носу или корме — четверть оборота; у галеры
/// (только нос) курс на цель не меняется; у чайки (нос и корма) цель в
/// передней полусфере встречает нос, в задней — корма (по той же причине
/// сходимости, см. ветку `SHOT_BACK` ниже). Разбор и что проверить кадром —
/// `nk81b-naval.md` §3.
pub fn broadside_facing(sectors: u8, facing: V2, to: V2) -> V2 {
    use crate::class::{SHOT_BACK, SHOT_FORWARD, SHOT_LEFT, SHOT_RIGHT};
    let t = to.norm();
    let u = facing.norm();
    let sides = sectors.count_ones();
    if sides == 0 || t == V2::ZERO || u == V2::ZERO {
        return t;
    }
    let anglestep = Fx::from_num(360) / Fx::from_num(sides);
    let dot = u.x * t.x + u.y * t.y;
    let cross_y = -(u.x * t.y - u.y * t.x);
    // `vecangle >= 0` ⇔ `y` произведения не отрицателен (при нуле — 180 или 0
    // без знака, обе ветки оригинала дают неотрицательное число).
    let nonneg = cross_y >= Fx::ZERO;
    let lim = Fx::from_num(180) - anglestep;
    let has = |s: u8| sectors & s != 0;
    if has(SHOT_LEFT) && angle_ge(nonneg, dot, lim) {
        V2::new(-t.y, t.x)
    } else if has(SHOT_RIGHT) && angle_le(nonneg, dot, lim) {
        V2::new(t.y, -t.x)
    } else if has(SHOT_BACK) && !(has(SHOT_FORWARD) && dot > crate::rotate::cos_deg(anglestep / 2))
    {
        // Корма к цели. Буква (`+180` при `|vecangle| < anglestep/2`, то есть
        // корма — ПЕРЕДНЕЙ полусфере, нос — задней) не сходится ни для одной
        // цели: любой доворот выводит цель через траверз в другую полусферу,
        // и требование меняется на противоположное — чайка дёргалась бы у
        // траверза и не стреляла никогда. Взято сходящееся чтение с теми же
        // границами: ближний из двух секторов — нос в передней полусфере,
        // корма в задней. Вопрос владельцу — `nk81b-naval.md` §3.
        V2::new(-t.x, -t.y)
    } else {
        t
    }
}

/// `vecangle >= lim` при `vecangle = ±A`, `A = acos(dot) ∈ [0, 180]`,
/// `nonneg` — знак плюс. Без `acos`: сравнение косинусов (убывает на отрезке).
fn angle_ge(nonneg: bool, dot: Fx, lim: Fx) -> bool {
    if lim <= Fx::from_num(-180) {
        true
    } else if lim > Fx::from_num(180) {
        false
    } else if lim <= Fx::ZERO {
        nonneg || dot >= crate::rotate::cos_deg(-lim)
    } else {
        nonneg && dot <= crate::rotate::cos_deg(lim)
    }
}

/// `vecangle <= lim` — зеркало [`angle_ge`].
fn angle_le(nonneg: bool, dot: Fx, lim: Fx) -> bool {
    if lim >= Fx::from_num(180) {
        true
    } else if lim < Fx::from_num(-180) {
        false
    } else if lim >= Fx::ZERO {
        !nonneg || dot >= crate::rotate::cos_deg(lim)
    } else {
        !nonneg && dot <= crate::rotate::cos_deg(-lim)
    }
}

/// Обломки при гибели корабля — ветка `bship` в `_unit_DoExplosion`
/// (unit.script:11420-11510): для водного юнита, кроме рыболова (`:11427`),
/// 25 снарядов (`:11499`) из `gDestructListShip` = [`debriswood`,
/// `debriswood`, `PUEXPKORDEATH`] (weapon.script:619-622), каждый в точке
/// `px + (0.5 − rnd·gc_tiles_to_pixels·180)`, `pz + (0.5 − rnd·…·180)`
/// (`:11506`; `gc_tiles_to_pixels = 0.01875`, dmscript.global:173, то есть
/// сдвиг `0.5 − rnd·3.375` по каждой оси). Проверки границ карты у ветки
/// НЕТ (она только у зданий, `:11478`).
///
/// Порядок и число бросков ГПСЧ те же, что у оригинала: индекс в списке
/// (`:11503`), затем аргументы вызова слева направо — сдвиг по X, сдвиг по Z
/// и `uniqrnd` снаряда последним (`:11506`, сигнатура — weapon.script:1039).
/// Третий холостой, как у зданий ([`crate::building_combat::death_explosion`]);
/// `SetRandomKey(floor(uniqrnd·MaxInt))` (`:11453`) не воспроизводится по той
/// же причине — поток ГПСЧ у нас один и лежит в снапшоте. Зовётся из
/// [`crate::combat`] ДО убийства слота, как `OnDeath` у ещё живого объекта
/// (`ontagstates.inc:568-579`, только достроенный — у нас корабль всегда
/// достроен: каркас объектом не является).
pub(crate) fn death_explosion(w: &mut World, id: crate::world::UnitId) {
    let Some(u) = w.unit(id) else {
        return;
    };
    let c = &w.classes[u.class as usize];
    if !c.is_water() || c.usage == USAGE_FISHER {
        return;
    }
    let (pos, owner) = (u.pos, u.owner);
    let list = [
        crate::weapon::W_DEBRISWOOD,
        crate::weapon::W_DEBRISWOOD,
        crate::weapon::W_PUEXPKORDEATH,
    ];
    // `gc_tiles_to_pixels*180 = 3.375` тайла; `0.01875 = 3/160`.
    let spread = Fx::from_num(180 * 3) / 160;
    let half = Fx::ONE / 2;
    for _ in 0..SHIP_DESTRUCT_COUNT {
        let pick = w.rng.range(list.len() as u64) as usize;
        let rx = crate::projectile::random_unit(w);
        let rz = crate::projectile::random_unit(w);
        let _proj_uniqrnd = crate::projectile::random_unit(w);
        let at = V2::new(pos.x + half - rx * spread, pos.y + half - rz * spread);
        crate::projectile::detonate_at(
            w,
            list[pick],
            Some(crate::world::Target::Unit(id)),
            owner,
            crate::class::KIND_NONE,
            at,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Обломки корабля тратят ГПСЧ ровно как `_unit_DoExplosion`
    /// (unit.script:11499-11506): на каждый из 25 снарядов — индекс в списке
    /// (`:11503`), сдвиг по X, сдвиг по Z и `uniqrnd` (`:11506`), плюс у
    /// `debriswood` два броска его `childs` (число и вид, weapon.script:565;
    /// у `PUEXPKORDEATH` детей нет, `:558` закомментирована). Рыболов
    /// (`usage = fisher`, `:11427`) не тратит ни одного.
    #[test]
    fn ship_debris_draw_the_rng_exactly_like_the_script() {
        let mut classes = crate::scenario::m1_classes();
        let mut ship = classes[0].clone();
        ship.sid = "frigate".into();
        ship.media = crate::class::MEDIA_WATER;
        ship.usage = 25;
        let mut boat = ship.clone();
        boat.sid = "fishboat".into();
        boat.usage = USAGE_FISHER;
        classes.push(ship);
        classes.push(boat);
        let (ship, boat) = ((classes.len() - 2) as u16, (classes.len() - 1) as u16);
        let mut w = World::new(9, Map::open(32, 32), classes);
        let s = w.spawn(0, ship, Map::tile_center(16, 16));
        let b = w.spawn(0, boat, Map::tile_center(8, 8));
        let mut expect = w.rng.clone();
        death_explosion(&mut w, s);
        for _ in 0..SHIP_DESTRUCT_COUNT {
            let pick = expect.range(3);
            expect.next_u64();
            expect.next_u64();
            expect.next_u64();
            if pick != 2 {
                // `debriswood` → `childs` 1..1 × SMALL2: бросок числа и вид.
                expect.next_u64();
                expect.next_u64();
            }
        }
        assert_eq!(w.rng, expect, "порядок и число бросков — как в скрипте");
        let before = w.rng.clone();
        death_explosion(&mut w, b);
        assert_eq!(w.rng, before, "рыболов обломков не даёт");
    }

    /// Штраф ×1.1 достаётся РОВНО двум лучам из 72 — i = 1 и i = 6.
    /// Осевые (0°, 90°, 180°, 270° — это i = 0, 18, 36, 54), на которые
    /// целился автор оригинала, в диапазоны не попадают: `5i²` для них равно
    /// 0, 1620, 6480 и 14580.
    #[test]
    fn port_penalty_hits_only_two_rays() {
        let hit: Vec<i32> = (0..PORT_RAYS).filter(|i| port_ray_penalised(*i)).collect();
        assert_eq!(hit, vec![1, 6]);
        for axis in [0, 18, 36, 54] {
            assert!(!port_ray_penalised(axis), "луч {axis} штрафован");
        }
    }

    /// `stage = floor(progress*4)`, границы 0.25/0.5/0.75; на полном прогрессе
    /// стадии НЕТ (`floor(1.0*4) = 4` мимо всех веток `case`, :86-91).
    #[test]
    fn ship_dummy_stage_has_four_steps() {
        let need = 100;
        assert_eq!(ship_dummy_stage(0, need), Some(0));
        assert_eq!(ship_dummy_stage(24, need), Some(0));
        assert_eq!(ship_dummy_stage(25, need), Some(1));
        assert_eq!(ship_dummy_stage(49, need), Some(1));
        assert_eq!(ship_dummy_stage(50, need), Some(2));
        assert_eq!(ship_dummy_stage(75, need), Some(3));
        assert_eq!(ship_dummy_stage(99, need), Some(3));
        assert_eq!(
            ship_dummy_stage(100, need),
            None,
            "visual_none, а не стадия 3"
        );
        assert_eq!(ship_dummy_stage(7, 0), Some(0));
    }

    /// Период поиска воды: `0.1*31 - gc_unit_TimeEpsilon` = 3.075 с базы плюс
    /// личная фаза `uniqrnd`, округление вверх.
    ///
    /// Третий случай ОТДЕЛЯЕТ 3.075 от «просто 3.1»: при `uniqrnd = 0.025`
    /// верная база даёт ровно 62.0 тика (потолок не двигает), а забытый
    /// `gc_unit_TimeEpsilon` — 62.5, то есть 63. Первые два случая на эту
    /// ошибку слепы.
    #[test]
    fn find_best_position_period_is_sixty_two_ticks() {
        assert_eq!(find_best_position_ticks(Fx::ZERO), 62);
        // uniqrnd = 0.5 → (3.075 + 0.5)*20 = 71.5 → 72.
        assert_eq!(find_best_position_ticks(Fx::ONE / 2), 72);
        // uniqrnd = 0.025 → (3.075 + 0.025)*20 = 62.0 ровно.
        assert_eq!(find_best_position_ticks(Fx::from_num(25) / 1000), 62);
    }
}
