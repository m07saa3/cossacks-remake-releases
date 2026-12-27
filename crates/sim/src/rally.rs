//! Точка сбора здания: почему новобранцы НЕ становятся друг в друга.
//!
//! Оригинал: `FindBestPosition` (`units/building.inc/nothing.inc:212-289`),
//! вызов — там же, `:441-451`. Спрятанная суть механики в том, что юнит,
//! выходящий из здания, идёт НЕ в точку сбора `TObj.rallyx/rallyy`, а в её
//! персональный сдвиг `TObj.rallytmpx/rallytmpy`
//! (`_unit_GetBuildingExitData`, `unit.script:4280-4281`), и вот этот сдвиг
//! здание пересчитывает САМО, раз в `cProgressRallyPointTick = 31` тик своего
//! прогресса (`nothing.inc:13`, `:441`).
//!
//! # Три вещи, которые важно не спутать
//!
//! 1. **Точка выхода** (`ExitPoints`) — где юнит физически возникает. Она
//!    ОДНА и всегда одна и та же: `_unit_GetAbsLastExitPoint`
//!    (`unit.script:4253-4267`) берёт ПОСЛЕДНЮЮ точку списка, никакого
//!    перебора по кругу нет. У зданий оригинала точек 2 (162 записи
//!    `objcustom.cfg`) или 3 (13 записей), и предпоследняя нужна лишь для
//!    угла «из двери наружу» (`unit.script:4446-4451`). Это у нас уже так
//!    ([`crate::production::exit_point`]) и менять нечего.
//! 2. **Точка сбора** `rallyx/rallyy` — куда игрок сказал идти. Если он
//!    молчал, она равна точке выхода (`initial.inc:207-232`,
//!    `player.script:3025-3053`). То есть «все в одну точку» — это
//!    ЗАДУМАННЫЙ вход механики, а не её результат.
//! 3. **Временная точка сбора** `rallytmpx/rallytmpy` — то, что здание
//!    пересчитывает каждые 31 тик. Именно она разводит очередь: даже когда у
//!    точки сбора пусто, она получает случайный сдвиг ±0.5
//!    (`nothing.inc:283-284`), а когда там уже стоят — здание ищет свободную
//!    клетку решётки простаивающих по спирали (`:245-270`).
//!
//! Расхождение, которое чинит этот модуль: до него `rallytmp` у нас не было
//! вовсе, юниты шли в саму `rally`, а при неустановленной точке сбора
//! (`rally == exit_point`) приказа движения вообще не получали и оставались
//! стоять в точке рождения — ровно куча из отчёта владельца.
//!
//! # Решётка простаивающих (`gIdleGrid`)
//!
//! Спираль ищет клетку 0.8×0.8 (`gc_idlegrid_size`, `dmscript.global:48`),
//! в которой нет ни одного юнита, простоявшего дольше 3 с
//! (`_unit_IdleGridProgress`, `unit.script:6857-6884`). Своей решётки мы не
//! держим (см. таблицу в [`crate::grid`]): счётчик клетки считается на месте
//! по [`crate::grid::Grid`] — спираль обрывается на ПЕРВОЙ подходящей клетке,
//! поэтому проходов почти всегда единицы, а не сотни.

use crate::building::{USAGE_CENTER, USAGE_PORT};
use crate::fx::{Fx, V2};
use crate::map::{Layer, Map, TAG_NONE};
use crate::world::{Order, World};

/// `cProgressRallyPointTick` (`units/building.inc/nothing.inc:13`) — период
/// пересчёта `rallytmp` в тактах стейт-машины ЗДАНИЯ (не в тиках мира!).
/// Такт здания — 33 мс (`refbuilding.prop:171`), значит период 31·33 =
/// **1.023 с**; у шахты такт 25 мс (`eurcoa.prop:46`) — 0.775 с.
pub const RALLY_TICK: u32 = 31;

/// Числитель `gc_idlegrid_size = 0.8` (`dmscript.global:48`) — стороны клетки
/// решётки простаивающих в мировых единицах (тайлах).
pub const IDLE_CELL_NUM: i64 = 4;
/// Знаменатель [`IDLE_CELL_NUM`]: 4/5 = 0.8 без потери точности.
pub const IDLE_CELL_DEN: i64 = 5;

/// `maxdensityinrally = 1` и `maxdensityingrid = 1` (`nothing.inc:218-219`).
/// Первое — сколько тел рядом с точкой сбора ещё «не тесно», второе — сколько
/// простаивающих юнитов в клетке решётки ещё «свободно».
pub const MAX_DENSITY: usize = 1;

/// `standtime >= 3` с (`nothing.inc:234`) и `standtime > 3` с
/// (`unit.script:6863`) — в наших тиках по 1/20 с.
pub const STAND_TICKS: u16 = 3 * crate::TICK_RATE as u16;

/// `cSmallRadius = 2` (`nothing.inc:246`) — первая, короткая спираль.
pub const SMALL_RADIUS: i32 = 2;
/// `radius := 14` (`nothing.inc:245`) — вторая, дальняя спираль.
pub const BIG_RADIUS: i32 = 14;

/// `gc_obj_material_body = 1` (`dmscript.global:269`) — маска тел, по которой
/// оригинал отбирает соседей у точки сбора (`nothing.inc:225`).
const MATERIAL_BODY: u8 = 1;

/// Сторона клетки решётки простаивающих как [`Fx`].
fn idle_cell() -> Fx {
    Fx::from_num(IDLE_CELL_NUM) / Fx::from_num(IDLE_CELL_DEN)
}

/// `GetSpiralStepsByRadius` (`nothing.inc:137-140`):
/// `(r*2+1)^2 + 3 + (r-1)*4`. Для 2 — 32, для 14 — 896.
pub fn spiral_steps(radius: i32) -> i32 {
    (radius * 2 + 1) * (radius * 2 + 1) + 3 + (radius - 1) * 4
}

/// `_misc_PosToIdleGridIndices` (`misc.script:1944-1951`). У оригинала карта
/// центрирована в нуле и к точке прибавляется полширины; у нас координаты уже
/// от нуля, поэтому слагаемое не нужно, а формула та же.
pub fn idle_cell_of(p: V2) -> (i32, i32) {
    let s = idle_cell();
    (
        (p.x / s).floor().to_num::<i32>(),
        (p.y / s).floor().to_num::<i32>(),
    )
}

/// Обратное преобразование: НИЖНИЙ УГОЛ клетки, а не центр — оригинал
/// проверяет коллизию именно по `x*gc_idlegrid_size - hmapx`
/// (`nothing.inc:161`).
pub fn idle_cell_origin(gx: i32, gy: i32) -> V2 {
    let s = idle_cell();
    V2::new(Fx::from_num(gx) * s, Fx::from_num(gy) * s)
}

/// Фаза тика: накопить «сколько юнит стои́т» и пересчитать `rallytmp` у
/// зданий, которым пришёл черёд.
///
/// Стои́т ПОСЛЕ [`crate::production::run`], как и в оригинале: блок
/// `nothing.inc:441` идёт следом за `ExecuteState('DoProgressOrders')`
/// (`:438`). Значит новобранец этого тика уходит по `rallytmp`, посчитанной
/// на одном из прошлых тиков, — и это ровно порядок оригинала.
pub(crate) fn run(w: &mut World) {
    stand_pass(w);
    for bi in 0..w.buildings.len() {
        if !w.buildings[bi].alive {
            continue;
        }
        // `arg_obj.progresstick mod cProgressRallyPointTick = 0`
        // (`nothing.inc:441`) — счётчик тактов САМОГО объекта, а не мировой
        // тик: такт здания 33 мс (шахты 25 мс), а фаза у каждого своя, так
        // что здания, поставленные даже в один тик, пересчитываются в разные.
        // Значение читается ДО инкремента — его делает `cadence::commit` в
        // конце тика мира. За тик здание успевает один-два такта, поэтому
        // спрашиваем гейт по всем тактам тика ([`crate::cadence::gate`]);
        // повторно за один тик мира `FindBestPosition` не гоняем — мир между
        // тактами не менялся, результат был бы тот же.
        let b = &w.buildings[bi];
        if !b.built || !crate::cadence::gate(b.progress_tick, b.sm_ticks, RALLY_TICK) {
            continue;
        }
        if !can_set_rally(w, bi) {
            continue;
        }
        if let Some(p) = find_best_position(w, bi) {
            w.buildings[bi].rally_tmp = w.map.clamp(p);
        }
    }
    disperse_idle_units(w);
}

/// `TObj.standtime` (`units/unit.inc/nothing.inc:157-165`): растёт, пока юнит
/// не идёт и ничего не делает, и обнуляется сменой состояния
/// (`settagstates.inc:78`).
///
/// Условие оригинала — ДВА бита, и ни один из них не про очередь приказов
/// (`u/nothing.inc:157-159`):
///
/// ```text
/// bIdleAction := (statetag and gc_statetag_action_none<>0) and (statetag and gc_statetag_execute_none<>0)
/// bIdleMove   := (statetag and gc_statetag_move_walk)=0
/// if bIdleAction and bIdleMove then standtime := standtime+deltatime
/// ```
///
/// Наше «ничего не делает» — отсутствие погони и приказ, который УЖЕ НИЧЕГО
/// НЕ ТРЕБУЕТ: пустой ([`Order::Idle`]) либо `Move` с `arrived = true`.
/// Разбирать `statetag`-маски по битам нам нечем, а все прочие занятия (бой,
/// добыча, стройка, коридор рождения) дают непустой незакрытый приказ.
///
/// **Дошедший `Move` считается стоянием, и это не вольность** (найдено на
/// кирпиче N-K63). У нас приказ `Move` после прибытия НЕ превращается в
/// `Idle` — он остаётся с `arrived = true`, и юнит стои́т в нём вечно. Пока
/// такой юнит не считался стоящим, `standtime` у осевшей очереди новобранцев
/// оставался нулём, а значит для НИХ `standcount` в [`find_best_position`]
/// был нулём и ветка СПИРАЛИ (`nothing.inc:245-270`) не срабатывала —
/// точку сбора разводил только случайный сдвиг ±0.5. А это единственный
/// продуктовый путь к точке сбора: новобранец приходит туда приказом `Move`.
///
/// Два других входа в спираль работали и до правки, ею не тронуты и здесь не
/// «чинятся»: `on_collision` (см. [`find_best_position`]) от `standcount` не
/// зависит вовсе, а юнита с ПУСТЫМ приказом старый предикат считал стоящим —
/// это и проверяет тест `tests/rally.rs::a_crowded_rally_sends_the_next_recruit_to_a_free_grid_cell`.
///
/// В оригинале бит `gc_statetag_move_walk` у дошедшего юнита снят
/// (`onendpointreached.inc:23`, `:29`), то есть `standtime` растёт.
fn stand_pass(w: &mut World) {
    for u in w.units.iter_mut() {
        if !u.alive {
            continue;
        }
        let done = matches!(u.order, Order::Idle | Order::Move { arrived: true, .. });
        let idle = u.is_playable()
            && !u.walking
            && done
            && u.chase.is_none()
            && u.attack_state.is_none()
            && u.clip_ticks == 0;
        u.stand_time = if idle {
            u.stand_time.saturating_add(1)
        } else {
            0
        };
    }
}

/// Поиск места покоя одиночки (miscext.script:190–251,636–658).
/// Тот же lasttimebestposition, что в naval::run: срок переставляется
/// независимо от гейтов поиска (units/unit.inc/nothing.inc:567–585).
/// Период 3.075 + uniqrnd секунд (nothing.inc:16,582).
fn disperse_idle_units(w: &mut World) {
    const RADIUS: i32 = 6; // miscext.script:218.
    let max_radius = w.classes.iter().map(|c| c.radius).max().unwrap_or(Fx::ZERO);
    for i in 0..w.units.len() {
        if !w.units[i].is_playable() || w.class_of(&w.units[i]).is_water() {
            continue;
        }
        if w.units[i].best_pos_timer == 0 {
            // Старые снапшоты сухопутных юнитов хранят 0. Восстанавливаем
            // расфазированное начало из uniqrnd, не выдавая всем поиск сразу.
            w.units[i].best_pos_timer =
                crate::naval::find_best_position_phase_ticks(w.units[i].uniqrnd).max(1);
        }
        let left = w.units[i].best_pos_timer.saturating_sub(1);
        w.units[i].best_pos_timer = left;
        if left != 0 {
            continue;
        }
        w.units[i].best_pos_timer = crate::naval::find_best_position_ticks(w.units[i].uniqrnd);
        let u = &w.units[i];
        let class = w.class_of(u);
        if u.stand_time <= crate::TICK_RATE as u16
            || u.squad.is_some()
            || !u.queue.is_empty()
            || class.usage == crate::naval::USAGE_FISHER
            || class.speed <= Fx::ZERO
        {
            continue;
        }
        let at = u.pos;
        let (tx, ty) = crate::map::Map::tile_of(at);
        let scan = (class.radius + max_radius).ceil().to_num::<i32>();
        let mut standcount = 0;
        'neighbors: for y in ty - scan..=ty + scan {
            for x in tx - scan..=tx + scan {
                for j in w.scratch.grid.iter_tile(&w.map, x, y) {
                    let j = j as usize;
                    let o = &w.units[j];
                    if i == j || !o.is_playable() || o.stand_time < STAND_TICKS {
                        continue;
                    }
                    let touch = class.radius + w.class_of(o).radius;
                    if (o.pos - at).len_sq() < touch * touch {
                        standcount += 1;
                        if standcount > 3 {
                            break 'neighbors;
                        } // miscext.script:211–215.
                    }
                }
            }
        }
        if standcount <= 3 {
            continue;
        }
        // 8..23 включительно, плотность 1: miscext.script:219–225.
        let minind = 8 + w.rng.range(16) as i32;
        let goal =
            if let Some((x, y)) = spiral_search(w, at, minind, spiral_steps(RADIUS) - 1, RADIUS) {
                let origin = idle_cell_origin(x, y);
                origin
                    + V2::new(
                        crate::projectile::random_unit(w) * idle_cell(),
                        crate::projectile::random_unit(w) * idle_cell(),
                    )
            } else {
                // При полном отсутствии клетки — окружность радиуса 6 тайлов
                // (miscext.script:236–246), независимо от размера idle grid.
                at + crate::rotate::rotate_y(
                    Fx::from_num(RADIUS),
                    crate::projectile::random_unit(w) * 360,
                )
            };
        // miscext.script:226,241 — отказ без повторной пробы и без броска угла.
        if !rest_point_free(&w.map, goal) {
            continue;
        }
        let dir = crate::rotate::rotate_y(Fx::ONE, crate::projectile::random_unit(w) * 360);
        crate::orders::add(
            &mut w.units[i],
            Order::Move {
                goal,
                field: goal,
                loose_slot: false,
                attack: false,
                arrived: false,
                dir,
                landing: false,
                runaway: false,
            },
            true,
            false,
        );
        w.units[i].stand_time = 0;
    }
}

/// Гейт оригинала `nothing.inc:441`: `bcansetrally and usage <> center and
/// usage <> port`.
///
/// Сам `bcansetrally` — [`crate::BuildingClass::can_set_rally`]
/// (`CanSetRallyPointByObjBase`, unit.script:583-591; присваивание в поле —
/// `unit.script:2643`). Кирпич N-R1-e/N-K13d свёл сюда обе копии предиката:
/// раньше здесь стоял его двойник `_unit_CanSetRallyPoint`
/// (unit.script:6612-6626) без явного исключения мельницы, теперь ветка
/// `usage <> gc_obj_usage_mill` (`:586`, она есть и у двойника на `:6617`)
/// живёт в одном месте.
fn can_set_rally(w: &World, bi: usize) -> bool {
    let Some(bc) = w.building_classes.get(w.buildings[bi].class as usize) else {
        return false;
    };
    if bc.usage == USAGE_CENTER || bc.usage == USAGE_PORT {
        return false;
    }
    bc.can_set_rally()
}

/// Тела в радиусе 1 от точки сбора — список оригинала
/// `_misc_MakeListObjectsInRadiusOptimized(rx, ry, 1, true, 1 shl body, 0, …)`
/// (`nothing.inc:225`). Порядок — по тайлам окна, внутри тайла по решётке: он
/// влияет только на порядок подсчёта `standcount`, а тот считает до двух.
fn bodies_in_radius(w: &World, at: V2) -> Vec<usize> {
    let mut out = Vec::new();
    let (tx, ty) = (at.x.floor().to_num::<i32>(), at.y.floor().to_num::<i32>());
    for x in (tx - 1)..=(tx + 1) {
        for y in (ty - 1)..=(ty + 1) {
            for ui in w.scratch.grid.iter_tile(&w.map, x, y) {
                let u = &w.units[ui as usize];
                if !u.is_playable() {
                    continue;
                }
                if w.classes[u.class as usize].material != MATERIAL_BODY {
                    continue;
                }
                if (u.pos - at).len() <= Fx::ONE {
                    out.push(ui as usize);
                }
            }
        }
    }
    out
}

/// Сколько простаивающих юнитов в клетке решётки — значение `gIdleGrid[x, y]`
/// оригинала (`unit.script:6857-6884`), посчитанное на месте.
fn idle_count(w: &World, gx: i32, gy: i32) -> usize {
    let s = idle_cell();
    let lo = idle_cell_origin(gx, gy);
    let hi = V2::new(lo.x + s, lo.y + s);
    let (tx0, ty0) = (lo.x.floor().to_num::<i32>(), lo.y.floor().to_num::<i32>());
    let (tx1, ty1) = (
        (hi.x - Fx::DELTA).floor().to_num::<i32>(),
        (hi.y - Fx::DELTA).floor().to_num::<i32>(),
    );
    let mut n = 0;
    for x in tx0..=tx1 {
        for y in ty0..=ty1 {
            for ui in w.scratch.grid.iter_tile(&w.map, x, y) {
                let u = &w.units[ui as usize];
                // `standtime > 3` — строго, как в `_unit_IdleGridProgress`.
                if u.is_playable() && u.stand_time > STAND_TICKS && idle_cell_of(u.pos) == (gx, gy)
                {
                    n += 1;
                }
            }
        }
    }
    n
}

/// `GetMapCollisionTag(x, z, True) = 0` (dmscript.global:84–92,
/// building.inc/nothing.inc:165,176,190,201,223,257,272,284,
/// miscext.script:143,154,168,179,226,241). Для места отдыха нужен нулевой
/// тег слоя зданий, в том числе на проходимых мостах и растяжках земли.
fn rest_point_free(map: &Map, p: V2) -> bool {
    map.tag_at(p, Layer::Buildings) == TAG_NONE
}

/// `ProcessSpiralIdleGridSearch` (`nothing.inc:146-210`) — обход клеток
/// кольцами вокруг точки, с ПРОПУСКОМ первых `minind` шагов и обрывом на
/// `maxind`. Пропуск и есть разброс: `minind` разыгран, поэтому две подряд
/// заявки от одного здания приходят в разные клетки одного кольца.
fn spiral_search(w: &World, at: V2, minind: i32, maxind: i32, radius: i32) -> Option<(i32, i32)> {
    let (px, py) = idle_cell_of(at);
    let mut ind = 1;
    let probe = |ind: i32, x: i32, y: i32| -> bool {
        if ind < minind || ind >= maxind {
            return false;
        }
        rest_point_free(&w.map, idle_cell_origin(x, y)) && idle_count(w, x, y) < MAX_DENSITY
    };
    for rad in 1..=radius {
        for i in -rad..=rad {
            if probe(ind, px - rad, py + i) {
                return Some((px - rad, py + i));
            }
            ind += 1;
            if probe(ind, px + rad, py + i) {
                return Some((px + rad, py + i));
            }
            ind += 1;
        }
        for i in -rad..=rad {
            if probe(ind, px + i, py - rad) {
                return Some((px + i, py - rad));
            }
            ind += 1;
            if probe(ind, px + i, py + rad) {
                return Some((px + i, py + rad));
            }
            ind += 1;
        }
    }
    None
}

/// `_misc_GetPositionOnLine` (`misc.script:1704-1721`): точка на луче из
/// `from` в `to` на расстоянии `dist`. Вырожденный случай (точки совпали)
/// оригинал разыгрывает по обеим осям — здесь так же.
fn position_on_line(w: &mut World, from: V2, to: V2, dist: Fx) -> V2 {
    let d = to - from;
    let len = d.len();
    if len > Fx::ZERO {
        from + d.scale(dist / len)
    } else {
        let sx = Fx::ONE - crate::projectile::random_unit(w) * 2;
        let sy = Fx::ONE - crate::projectile::random_unit(w) * 2;
        V2::new(from.x + sx * dist, from.y + sy * dist)
    }
}

/// `FindBestPosition` (`nothing.inc:212-289`) — дословно, включая порядок
/// бросков `random`: он задаёт поток случайности и потому часть контракта.
fn find_best_position(w: &mut World, bi: usize) -> Option<V2> {
    let b_pos = w.buildings[bi].pos();
    // Оригинал читает `TObj.rallyx/rallyy`, а НЕ `rallytmp`: пересчёт всегда
    // идёт от точки, поставленной игроком, и сдвиги не накапливаются.
    let r = w.buildings[bi].rally;
    let on_collision = !rest_point_free(&w.map, r);
    let list = bodies_in_radius(w, r);
    let p = if list.len() > MAX_DENSITY || on_collision {
        let mut standcount = 0usize;
        for &ui in &list {
            if w.units[ui].stand_time >= STAND_TICKS {
                standcount += 1;
                if standcount > MAX_DENSITY {
                    break;
                }
            }
        }
        if standcount <= MAX_DENSITY && !on_collision {
            return None;
        }
        let cell = idle_cell();
        // `minind := 1+floor(random*8)` (`nothing.inc:247`).
        let minind = 1 + w.rng.range(8) as i32;
        let mut at = r;
        if spiral_search(w, at, minind, spiral_steps(SMALL_RADIUS) - 1, SMALL_RADIUS).is_none() {
            // Короткая спираль забита — центр поиска СДВИГАЕТСЯ К ЗДАНИЮ на
            // две клетки (`nothing.inc:250`), и дальняя спираль идёт уже
            // оттуда.
            at = position_on_line(w, at, b_pos, cell * Fx::from_num(SMALL_RADIUS));
        }
        let found = spiral_search(w, at, minind, spiral_steps(BIG_RADIUS) - 1, BIG_RADIUS);
        if let Some((gx, gy)) = found {
            let o = idle_cell_origin(gx, gy);
            let jx = crate::projectile::random_unit(w) * cell;
            let jy = crate::projectile::random_unit(w) * cell;
            V2::new(o.x + jx, o.y + jy)
        } else {
            // `px := radius; pz := 0; VectorRotateY(...)` (`nothing.inc:264-268`):
            // здесь `radius` — те же 14, но уже как РАССТОЯНИЕ В МИРОВЫХ
            // единицах, а не число клеток. Это оригинальная небрежность, и мы
            // её повторяем: ветка срабатывает, только если все 896 клеток
            // дальней спирали заняты.
            let deg = crate::projectile::random_unit(w) * 360;
            // Знак поворота роли не играет: угол разыгран на полном круге.
            // Полный круг у `sin_deg`/`cos_deg` появился только в N-K80 —
            // до него эта ветка (все 896 клеток дальней спирали заняты)
            // подавала `random*360` в ряд для МАЛЫХ углов и давала мусор.
            // Теперь считается верно С ТОЧНОСТЬЮ ДО ЗЕРКАЛА ПО ОСИ Z:
            // оригинал даёт `(cos θ, −sin θ)` (`0x004a3c50-0x004a3c6d`, тем же
            // знаком идёт измеренная `dir_from_roll`), у нас `(cos θ, +sin θ)`.
            // При равномерном угле распределение то же, а поток ГПСЧ у нас
            // свой — различить нечем.
            let dir = V2::new(crate::rotate::cos_deg(deg), crate::rotate::sin_deg(deg));
            let jx = crate::projectile::random_unit(w) * cell;
            let jy = crate::projectile::random_unit(w) * cell;
            let far = Fx::from_num(BIG_RADIUS);
            V2::new(at.x + dir.x * far + jx, at.y + dir.y * far + jy)
        }
    } else {
        // Пусто у точки сбора — и всё равно сдвиг: `px := rx+(0.5-random)`
        // (`nothing.inc:283-284`). Ровно он и разводит первых новобранцев.
        let half = Fx::ONE / 2;
        let px = r.x + (half - crate::projectile::random_unit(w));
        let py = r.y + (half - crate::projectile::random_unit(w));
        V2::new(px, py)
    };
    rest_point_free(&w.map, p).then_some(p)
}
