//! Атака при СТОЛКНОВЕНИИ тел — `_misc_Collided` (`lib/miscext.script:1237-1290`).
//!
//! Механика, из-за которой в оригинале рукопашные толпы дерутся, а не
//! протекают друг сквозь друга: юнит, идущий обычным `Move` и упёршийся во
//! вражеское тело, бьёт его, а исходный приказ движения уезжает в слот 1 и
//! продолжится после боя. Кирпич N-R1-b, спека —
//! `docs/spec/revision-lib-sweep.md` §4.2.
//!
//! # Регистрация обработчика в оригинале
//!
//! Правила столкновений ставятся КАЖДОМУ юниту при рождении
//! (`units/unit.inc/initial.inc:305-318`) и переставляются оптом в
//! `_misc_SetUseCollision` (`lib/miscext2.script:2789-2815`):
//!
//! ```text
//! SetGameObjectMyRuleCollidedExecFr(4, 35.0, False); // no collide event with friendly  :305
//! SetGameObjectMyRuleCollidedExecEn(2, 90.0, False); // collide event with enemy in front for 90 fov  :306
//! SetGameObjectMyRuleCollidedExecNl(4, 35.0, False); // no collide event with neutral   :307
//! if gbool_use_collision then
//!    SetGameObjectMyCollidedStateName('_misc_Collided');                                :310
//! ```
//!
//! `gbool_use_collision := True` в бутстрапе (`data/scripts/dmscript.source:68`),
//! то есть механика включена в обычной партии; отключает её только отладочная
//! чат-команда `col` (`miscext2.script:3037-3042`). `_misc_Uncollided` пуст
//! (`miscext.script:1293-1295`) — обратного события нет.
//!
//! Отсюда ТРИ гейта самого события, помимо тела обработчика:
//!
//! 1. событие бывает только с ВРАГОМ (`Fr`/`Nl` — режим 4, «события нет»);
//! 2. враг должен быть В ПЕРЕДНЕЙ ПОЛУСФЕРЕ шириной 90° (режим 2, угол 90);
//! 3. правило висит на КАЖДОМ из двух объектов, поэтому событие поднимает
//!    любой из них, кто видит другого перед собой.
//!
//! # Тело `_misc_Collided` (miscext.script:1237-1290)
//!
//! ```text
//! if (_net_IsOffline or _net_IsServer) and not _net_IsReplay
//!    and GetGameObjectPlayableObjectByHandle(hnd) then                       :1239
//!    trg := GetGameObjectStateCollisionObjectByHandle(hnd);                  :1240
//!    if GetGameObjectPlayableObjectByHandle(trg) then     // dead buildings  :1241
//!       ... pobj2 = nil ⇒ exit   // юнит ещё не инициализирован             :1247
//!       if (objprop(hnd).material=body) and (objprop(trg).material=body) then :1250
//!          if GetGameObjectTrackPointMovementModeIntByHandle(hnd)<>0 then     :1252
//!             res := _unit_TryAttack(hnd, trg, false);                        :1255
//!             if res <= gc_result_tryattack_outofrange then                   :1256
//!                if not (orders[0]=move and progress=runaway) then            :1258
//!                   if (orders[0]=attackobj) and (orders[0].info.trg<>trg) then :1260
//!                      _unit_SetOrderTrg(hnd, 0, trg, True)                    :1261
//!                   else
//!                      _unit_OrderAttack(hnd, trg, True, False, False);        :1263
//!          if GetGameObjectTrackPointMovementModeIntByHandle(trg)<>0 then      :1268
//!             ... то же самое, стороны переставлены                           :1271-1279
//! ```
//!
//! * авторитетная сторона (`:1239`) — у нас это просто ядро;
//! * `material = gc_obj_material_body` у ОБОИХ (`:1250`): пехота, конница,
//!   крестьяне. Пушка (`iron`) и здание (`building`) в механике не участвуют
//!   ни одной стороной;
//! * гейт «движется» (`:1252`, `:1268`) — СВОЙ у каждой стороны: стоящий юнит
//!   от чужого толчка приказа не получает, а движущийся, толкнувший стоящего
//!   врага, атакует;
//! * `bDoFirst = True, bClearOrders = False, bLockTrg = False` (`:1263`) —
//!   приказ атаки вклинивается ПЕРЕД текущим, очередь цела, цель не залочена
//!   (значит бросится за пределами `searchradius` по обычным правилам
//!   [`crate::combat`]).
//!
//! # Осознанные расхождения
//!
//! 1. **Событие уровневое, а не фронтовое.** У оригинала столкновение —
//!    событие движка, оно поднимается в момент КОНТАКТА. У нас пас идёт каждый
//!    тик по перекрывающимся телам, поэтому «контакт» держится, пока тела
//!    перекрыты. Чтобы это не выродилось в 12 одинаковых приказов атаки в
//!    очереди за 12 тиков, [`collide_side`] НИЧЕГО не делает, если юнит уже
//!    атакует именно этого врага приказом слота 0. Наблюдаемо это совпадает с
//!    оригиналом (юнит и так дерётся с ним), а очередь остаётся целой.
//!    Второй естественный ограничитель — гейт «движется»: вступив в бой, юнит
//!    останавливается ([`crate::movement`] снимает `walking`), и пас его
//!    больше не трогает.
//! 2. **`res <= gc_result_tryattack_outofrange`** (`:1256`) заменён предикатом
//!    [`can_engage`]: цель жива, играбельна, враг, и по ней ВЫБИРАЕТСЯ СТВОЛ на
//!    дистанции контакта. Это ровно та ветка, по которой `_unit_TryAttack`
//!    отдаёт `targetnotvalid`: `weapon = -1` ⇒ `res := targetnotvalid` — это
//!    `else` у `if (weapon>-1) then` (`unit.script:7915`), сама ветка —
//!    `:8360-8367`, присваивание на `:8363`. Полный автомат `_unit_TryAttack`
//!    (800 строк, развороты, STP, топология) в этом гейте не воспроизводится.
//! 3. **`chase` не выставляется тут же.** Оригинал в `_misc_Collided` сначала
//!    БЬЁТ (`_unit_TryAttack`), потом ставит приказ; у нас приказ ставится, а
//!    цель, ствол и радиусы разбирает [`crate::combat::acquire`] следующего
//!    тика — тем же кодом, что и для приказа игрока. Задержка ровно один тик
//!    (0.05 с), той же природы, что документированное расхождение
//!    `select_slots` (`combat/acquire.rs`, `fn select_slots`).
//! 4. **Runaway** (`:1258`): при отходе не вклиниваем приказ атаки.
//!    Учитываем и стойку владельца, и фактический режим Move.
//! 5. **Баг оригинала не переносится.** В зеркальной половине (`:1276`)
//!    сравнение написано с опечаткой: `TObj(pobj2).orders[0].info.trg<>trg`
//!    вместо `<>hnd`, то есть цель приказа сверяется с САМИМ объектом. Ветка
//!    от этого почти всегда истинна и делает `SetOrderTrg(trg, 0, hnd)` — то
//!    же, что и правильная запись, только ещё и когда цель уже совпадает.
//!    Наблюдаемой разницы нет (присваивание идемпотентно), поэтому обе
//!    половины у нас идут по одному коду [`collide_side`].

use crate::class::MATERIAL_BODY;
use crate::fx::{Fx, V2};
use crate::world::{Order, Stance, Target, UnitId, World};

/// Ширина фронтального сектора события: `SetGameObjectMyRuleCollidedExecEn(2,
/// 90.0, False)` — «collide event with enemy in front for 90 fov»
/// (`units/unit.inc/initial.inc:306`, `miscext2.script:2803`). Читаем 90 как
/// ПОЛНЫЙ раствор конуса, то есть ±45° от направления взгляда: у соседних
/// правил (`Fr`/`Nl`) режим 4 = «события нет», и угол в них ничего не значит,
/// так что откалибровать число по ним нельзя. **Трактовка не выводится из
/// данных — вопрос владельцу открыт в `docs/port/questions.md`** (полный
/// раствор против полуугла ±90°); смена ответа правит одну строку ниже и
/// требует перегенерации боевых голденов.
///
/// Проверка без тригонометрии: враг в конусе ⇔ `dot(facing, d) >= 0` и
/// `dot² >= cos²45°·|d|² = |d|²/2`, то есть `2·dot² >= |d|²`.
fn in_front(facing: V2, d: V2) -> bool {
    let dot = facing.x * d.x + facing.y * d.y;
    if dot < Fx::ZERO {
        return false;
    }
    dot * dot * 2 >= d.len_sq()
}

/// Один тик механики. Стои́т между [`crate::movement`] и
/// [`crate::combat::attack`]: позиции и флаг `walking` уже осели, а приказ,
/// поставленный здесь, разберёт `acquire` следующего тика.
pub(crate) fn run(w: &mut World) {
    let grid = std::mem::take(&mut w.scratch.grid);
    for i in 0..w.units.len() {
        if !eligible(w, i) {
            continue;
        }
        let (pos, facing, owner) = {
            let u = &w.units[i];
            (u.pos, u.facing, u.owner)
        };
        let r_i = w.classes[w.units[i].class as usize].radius;
        let (tx, ty) = crate::map::Map::tile_of(pos);
        for dy in -1..=1 {
            for dx in -1..=1 {
                for j in grid.iter_tile(&w.map, tx + dx, ty + dy) {
                    let j = j as usize;
                    if j == i || !eligible(w, j) {
                        continue;
                    }
                    if !w.is_enemy(owner, w.units[j].owner) {
                        continue;
                    }
                    // Ни одна сторона не движется — событие бессмысленно
                    // (`:1252` и `:1268` оба закрыты). Дешёвый отсев ДО
                    // геометрии: в стоячей толпе перекрытий много.
                    if !w.units[i].walking && !w.units[j].walking {
                        continue;
                    }
                    // Собственно столкновение: тела перекрылись. Тот же
                    // предикат, по которому расталкивает `movement`.
                    let d = w.units[j].pos - pos;
                    let rr = r_i + w.classes[w.units[j].class as usize].radius;
                    if d.len_sq() >= rr * rr {
                        continue;
                    }
                    // Гейт правила `ExecEn(2, 90)`: событие поднимает тот, у
                    // кого враг ПЕРЕД НОСОМ. Пара (j, i) разбирается отдельно
                    // на своей итерации внешнего цикла — ровно потому, что
                    // правило висит на обоих объектах.
                    if !in_front(facing, d) {
                        continue;
                    }
                    // Порядок сторон — как в оригинале: сначала `hnd`
                    // (`:1252-1267`), потом `trg` (`:1268-1283`).
                    collide_side(w, i, j);
                    collide_side(w, j, i);
                }
            }
        }
    }
    w.scratch.grid = grid;
}

/// Объект годится в событие: играбелен (`GetGameObjectPlayableObjectByHandle`,
/// `:1239`, `:1241`) и его материал — `body` (`:1250`).
fn eligible(w: &World, i: usize) -> bool {
    w.units[i].is_playable() && w.classes[w.units[i].class as usize].material == MATERIAL_BODY
}

/// Одна сторона события: `a` столкнулся с `t` и, если движется и может его
/// бить, вцепляется в него (`miscext.script:1252-1267`).
fn collide_side(w: &mut World, a: usize, t: usize) {
    // `GetGameObjectTrackPointMovementModeIntByHandle(a) <> 0` (`:1252`).
    if !w.units[a].walking {
        return;
    }
    // Стойка «отход» — юнит не ввязывается (`:1258`).
    if w.units[a].stance == Stance::Runaway
        || matches!(w.units[a].order, Order::Move { runaway: true, .. })
    {
        return;
    }
    if !can_engage(w, a, t) {
        return;
    }
    let tid = Target::Unit(UnitId {
        index: t as u32,
        generation: w.units[t].generation,
    });
    match w.units[a].order {
        // Уже бьёт ДРУГУЮ цель — перецеливание на столкнувшегося
        // (`_unit_SetOrderTrg(hnd, 0, trg, True)`, `:1261`). Режим приказа
        // (`lock`) сохраняется: оригинал меняет только `info.trg`.
        Order::Attack { target, lock } if target != tid => {
            w.units[a].order = Order::Attack { target: tid, lock };
        }
        // Уже бьёт ЕГО — см. расхождение 1 в шапке модуля.
        Order::Attack { .. } => {}
        // Всё остальное (в том числе Move) — приказ атаки ВПЕРЁД текущего
        // (`_unit_OrderAttack(hnd, trg, True, False, False)`, `:1263`).
        _ => {
            crate::orders::add(
                &mut w.units[a],
                Order::Attack {
                    target: tid,
                    lock: false,
                },
                false,
                true,
            );
        }
    }
}

/// `res <= gc_result_tryattack_outofrange` (`miscext.script:1256`;
/// коды — `dmscript.global:988-991`): цель ВАЛИДНА для удара.
///
/// Валидность у `_unit_TryAttack` рушится ровно там, где не выбрался ствол:
/// весь разбор дистанций и тегов сидит внутри `if (weapon>-1) then`
/// (`unit.script:7915`), а его `else` (`:8361`) отдаёт
/// `res := gc_result_tryattack_targetnotvalid` (`:8363`, вся ветка —
/// `:8360-8367`). Ствол выбирает [`crate::class::select_weapon`] — тот же код,
/// что в бою; на дистанции контакта мушкетёр берёт штык, а мортира (у неё
/// `detectradiusmin` больше дистанции) не берёт ничего и в драку не лезет.
fn can_engage(w: &World, a: usize, t: usize) -> bool {
    let tid = Target::Unit(UnitId {
        index: t as u32,
        generation: w.units[t].generation,
    });
    let dist = (w.units[t].pos - w.units[a].pos).len();
    let c = &w.classes[w.units[a].class as usize];
    let bonus = crate::combat::height_range_bonus(
        w.map.height_at(w.units[a].pos),
        w.map.height_at(w.units[t].pos),
        c.is_artillery(),
    );
    let mmask = crate::class::mmask(w.target_material(tid));
    crate::class::select_weapon(c.slots(), mmask, c.kmask, dist, bonus, false).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: i64, y: i64, d: i64) -> V2 {
        V2::new(
            Fx::from_num(x) / Fx::from_num(d),
            Fx::from_num(y) / Fx::from_num(d),
        )
    }

    /// Раствор конуса события — ровно 90° ПОЛНЫХ, то есть ±45° от взгляда
    /// (`SetGameObjectMyRuleCollidedExecEn(2, 90.0, False)`,
    /// `units/unit.inc/initial.inc:306`). Граница ВКЛЮЧАЮЩАЯ: на самих 45°
    /// `2·dot² = |d|²`, и проверка стои́т как `>=`.
    ///
    /// Формула — единственная НОВАЯ геометрия модуля, поэтому пришпилена
    /// отдельно от сценарных тестов (`crates/sim/tests/collide.rs`).
    #[test]
    fn front_cone_is_90_degrees_total() {
        let east = V2::new(Fx::ONE, Fx::ZERO);
        // Прямо по курсу.
        assert!(in_front(east, v(1, 0, 1)));
        // Ровно 45° вверх и вниз — граница внутри.
        assert!(in_front(east, v(1, 1, 1)));
        assert!(in_front(east, v(1, -1, 1)));
        // На волос за 45° — снаружи.
        assert!(!in_front(east, v(100, 101, 100)));
        assert!(!in_front(east, v(100, -101, 100)));
        // Точно вбок (90°) и назад — снаружи.
        assert!(!in_front(east, v(0, 1, 1)));
        assert!(!in_front(east, v(-1, 0, 1)));
        assert!(!in_front(east, v(-1, 1, 1)));
        // Совпавшие точки (d = 0) считаются контактом «в лоб»: делить не на
        // что, а пара заведомо перекрыта.
        assert!(in_front(east, V2::ZERO));
        // Взгляд не обязан быть осевым: то же самое вокруг диагонали.
        let ne = v(1, 1, 1).norm();
        assert!(in_front(ne, v(1, 0, 1)));
        assert!(in_front(ne, v(0, 1, 1)));
        assert!(!in_front(ne, v(1, -1, 1)));
        assert!(!in_front(ne, v(-1, 1, 1)));
    }
}
