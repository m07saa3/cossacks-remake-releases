//! Выход новорождённого «из ворот» — коридор точек `ExitPoints`.
//!
//! Спека — `docs/spec/unit-birth-exit.md`. Оригинал: `_unit_OrderLeave`
//! (`unit.script:4425-4456`) ставит приказ `gc_obj_order_type_leavebuilding`,
//! диспетчер ведёт его (`miscext.script:431-490`), а САМ КОРИДОР врезается в
//! трек в `progress/progress.inc/nothing.inc:219-266`.
//!
//! # Что здесь происходит и почему это не «появиться рядом»
//!
//! Юнит рождается в ПОСЛЕДНЕЙ (наружной) точке выхода и **невидим**
//! (`visual_hide`, `player.script:3502-3503`). Когда приходит посчитанный
//! путь, движок телепортирует его НАЗАД, в `exitPoints[0]` — внутрь контура
//! здания (`SetGameObjectPosition`, `nothing.inc:245-250`), показывает
//! (`visual_none` + `SetGameObjectVisible(true)`, `:252-254`), разворачивает
//! (`_unit_SetDirection(hnd, ep[0].x-ep[1].x, ep[0].z-ep[1].z)`, `:257`) и
//! врезает точки выхода в ГОЛОВУ трека (`:259-266`). Отсюда и картинка «юнит
//! вышел из ворот», а не «возник сбоку».
//!
//! Пока индекс текущей точки трека меньше числа точек выхода, юнит остаётся в
//! `gc_statetag_essential_birth` (`miscext.script:466-472`): он не выбирается,
//! не имеет кольца, не участвует в бою и не слушает игрока. У нас это один
//! предикат [`crate::world::Unit::is_playable`], и его уже спрашивают все
//! фазы тика — поэтому отдельных проверок «а не рождается ли» по коду ядра
//! нет.
//!
//! # Коридор идёт СКВОЗЬ здание
//!
//! Точки врезаны в трек напрямую, занятость клеток в этой ветке не
//! проверяется вовсе (`nothing.inc:219-266` — ни одного `GetMapCollisionTag`),
//! а `essential_birth` снимает юнита с решётки столкновений и режет радиус
//! пересечения 0.16 → 0.064 тайла. То есть новорождённый проходит контур
//! собственного здания насквозь. Поэтому шаг коридора здесь свой, без
//! [`crate::movement::run`]: тот бы упёрся в непроходимые полуклетки здания и
//! юнит остался бы замурован.
//!
//! # Чего в оригинале НЕТ
//!
//! Таймаута и телепорта «наружу» при перекрытом выходе нет. Есть два штатных
//! конца: нормальное прохождение последней точки и антизависание «стои́т
//! дольше секунды» (`unit.inc/nothing.inc:149`), которое мы и держим
//! счётчиком [`Order::LeaveBuilding::stand`].

use crate::fx::Fx;
use crate::world::{Order, World};

/// Порог антизависания — 20 тиков = 1 с (`standtime > 1`,
/// `unit.inc/nothing.inc:149`). Больше секунды в коридоре — выпускаем как
/// есть.
pub const HANG_TICKS: u8 = 20;

/// Ведёт коридоры выхода. Стои́т ДО [`crate::movement::run`]: та фаза
/// новорождённого не видит (`is_playable` на нём ложна), и двигать его больше
/// некому.
pub(crate) fn run(w: &mut World) {
    let dt = Fx::ONE / Fx::from_num(crate::TICK_RATE);
    for i in 0..w.units.len() {
        if !w.units[i].alive {
            continue;
        }
        let Order::LeaveBuilding {
            building,
            index,
            stand,
        } = w.units[i].order
        else {
            continue;
        };

        // Здание снесли, пока юнит выходил (`miscext.script:832-842`,
        // спека §5.3). Невидимого убиваем вместе со зданием: он ещё «внутри»
        // и показать его негде. Видимый уже стои́т на местности — он просто
        // перестаёт рождаться и становится обычным.
        let Some(b) = w.building(building) else {
            if index == u8::MAX {
                w.kill(crate::world::UnitId {
                    index: i as u32,
                    generation: w.units[i].generation,
                });
            } else {
                crate::orders::finish(&mut w.units[i]);
            }
            continue;
        };
        let base = b.pos();
        let points = w
            .building_classes
            .get(b.class as usize)
            .map(|bc| bc.exit_points.as_slice())
            .unwrap_or_default();
        // Коридора нет (у класса меньше двух точек выхода) — выпускаем сразу.
        if points.len() < 2 {
            crate::orders::finish(&mut w.units[i]);
            continue;
        }

        // Путь пришёл: телепорт в точку 0 внутрь контура и показ.
        if index == u8::MAX {
            // Разворот `_unit_SetDirection(ep[0] - ep[1])` (`nothing.inc:257`)
            // — БУКВАЛЬНО, решение владельца 2026-08-28. Вектор направлен от
            // второй точки к первой, то есть внутрь здания: юнит появляется
            // спиной к воротам и доворачивается уже на ходу. Конвенция
            // процедуры из скриптов не выводится (спека §7.1), владелец выбрал
            // букву скрипта.
            crate::corridor::start_exit(w, i, base + points[0], base + points[1]);
            w.units[i].order = Order::LeaveBuilding {
                building,
                index: 1,
                stand: 0,
            };
            // Показался — значит уже ИДЁТ. Тег `gc_statetag_move_walk` на
            // видимом юните коридора обязан стоять: диспетчер приказа
            // `leavebuilding` считает видимого без этого тега застрявшим и
            // обрывает коридор — `essential_none` + снятие приказа
            // (`lib/miscext.script:457-462`). Кадра «стои́т в воротах» у
            // оригинала поэтому нет ни одного (кирпич N-K101).
            continue;
        }

        // Шаг к следующей точке коридора.
        let k = index as usize;
        let count = points.len();
        if k >= count {
            release(w, i);
            continue;
        }
        let target = w.map.clamp(base + points[k]);
        let pos = w.units[i].pos;
        if crate::corridor::step_to(w, i, target, dt) {
            // В ядре углы коридора не срезаем. Следующую точку берём
            // только после точного попадания в текущую.
            let next = index.saturating_add(1);
            if next as usize >= count {
                release(w, i);
            } else {
                w.units[i].order = Order::LeaveBuilding {
                    building,
                    index: next,
                    stand: 0,
                };
            }
            continue;
        }
        // Антизависание: сдвинулись — счётчик обнуляется, нет — растёт.
        let moved = w.units[i].pos != pos;
        let stand = if moved { 0 } else { stand.saturating_add(1) };
        if stand >= HANG_TICKS {
            release(w, i);
            continue;
        }
        w.units[i].order = Order::LeaveBuilding {
            building,
            index,
            stand,
        };
    }
}

/// Коридор пройден: снять приказ и вернуть юнита в игру. Следующий приказ
/// очереди (рали-Move либо добыча) становится текущим сам —
/// [`crate::orders::finish`] его и промотает.
fn release(w: &mut World, i: usize) {
    w.units[i].walking = false;
    crate::orders::finish(&mut w.units[i]);
}
