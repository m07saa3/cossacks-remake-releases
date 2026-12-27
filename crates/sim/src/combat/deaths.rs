//! Фаза смертей: снос павших юнитов и зданий, цепь по стене, контратаки и
//! перенацеливание тех, кто остался без цели (`_misc_FixArgLists`).

use super::range::{region_reachable, seeks};
use super::*;

/// Фаза смертей и контратак — общая для рукопашной, выстрелов и взрывов.
///
/// 1. Юниты с `hp <= 0` убиваются по возрастанию индекса (free-list
///    детерминирован). Юнит, получивший смертельный урон раньше по проходу,
///    в этот же тик ещё успевает ударить — «одновременный» размен
///    (осознанное отличие от мгновенной смерти оригинала, m1-core.md).
/// 2. Здания с `hp <= 0` сносятся; смерть СЕГМЕНТА СТЕНЫ утаскивает за собой
///    соседние сегменты в радиусе 1.5 тайла (`_misc_DoWallDamage`,
///    miscext2.script:223-255) — цепная реакция ровно на одно звено, потому
///    что оригинал зовёт её только из `_misc_DoDamage` (miscext2.script:532).
/// 3. Контратаки: обстрелянная жертва без своего приказа отвечает обидчику,
///    но ТОЛЬКО если может его убить — `_unit_CanKill(trgHnd, goHnd)`
///    (miscext2.script:481). Иначе мушкетёры вечно бежали бы к башне.
pub(crate) fn apply_deaths(w: &mut World) {
    let mut dead = std::mem::take(&mut w.scratch.buf_u32);
    // Павшие этого тика вместе с местом смерти: `_misc_FixArgLists` ищет новую
    // цель ВОКРУГ ТРУПА (miscext.script:871), поэтому позиция нужна после
    // убийства слота.
    let mut corpses: Vec<(Target, V2)> = Vec::new();
    dead.clear();
    collect_dead_units(w, &mut dead);
    for &i in &dead {
        let generation = w.units[i as usize].generation;
        let id = UnitId {
            index: i,
            generation,
        };
        corpses.push((Target::Unit(id), w.units[i as usize].pos));
        // Обломки корабля — ДО убийства слота: `OnDeath` (`ontagstates.inc:
        // 568-579`) зовёт `_unit_DoExplosion` у ещё живого объекта. Урон
        // осядет в hp соседей, а их смерти — в следующем проходе (как у
        // зданий ниже).
        crate::naval::death_explosion(w, id);
        w.kill(id);
    }
    dead.clear();

    // Здания собираются ПОСЛЕ смертей юнитов, и это не косметика: взрыв
    // тонущего корабля (`naval::death_explosion` выше) может добить здание, и
    // оно обязано умереть тем же заходом — как было при полном проходе.
    collect_dead_buildings(w, &mut dead);
    for &i in &dead {
        let id = crate::building::BuildingId {
            index: i,
            generation: w.buildings[i as usize].generation,
        };
        if w.building(id).is_none() {
            continue; // уже утащен цепной смертью стены
        }
        let pos = w.buildings[i as usize].pos();
        // Взрыв обломков — ДО сноса: он читает футпринт и владельца
        // покойника. Урон идёт только по юнитам (`_misc_DoRoundDamage`
        // зданий не трогает, miscext2.script:589), поэтому цепной смерти
        // соседних зданий он не даёт.
        crate::building_combat::death_explosion(w, id);
        crate::building_combat::wall_chain_death(w, id);
        w.demolish_building(id);
        corpses.push((Target::Building(id), pos));
    }
    dead.clear();
    w.scratch.buf_u32 = dead;
    // С этого мгновения списки раненых ведутся дельтой: всё, что было живо и с
    // hp <= 0, только что умерло.
    w.scratch.hurt_valid = true;

    // `_unit_DestroyObj` → `_misc_FixArgLists` (miscext2.script:4248):
    // приказы на покойника снимаются у ВСЕХ, кто их держал, а тот, кто бил его
    // приказом `attackobj`, ищет новую цель вокруг трупа.
    fix_arg_lists(w, &corpses);

    let counters = std::mem::take(&mut w.scratch.counters);
    if !counters.is_empty() {
        // Регион-гейт контратаки (`_unit_SameRegionExt`, miscext2.script:490).
        // Топологию берём здесь: снос здания выше по фазе мог её
        // инвалидировать — `ensure` пересоберёт под уже осевшую карту.
        let mut topo = std::mem::take(&mut w.scratch.topology);
        topo.ensure(&w.map);
        for (atk, victim, kind) in &counters {
            let v = victim.index as usize;
            if !w.units[v].alive || !w.target_alive(*atk) {
                continue;
            }
            // `(TObj(pobj2).bsearchenemy) and (not TObjProp(pobjprop2).bpriest)`
            // (miscext2.script:481) — оба флага у ЖЕРТВЫ (`pobj2`), а не у
            // бьющего: «не атаковать» отменяет контратаку, и **подстреленный
            // СВЯЩЕННИК не отвечает** — он не воюет вовсе. До кирпича N-K17
            // вторая половина была недостижима (у священника не было ствола, и
            // он отсеивался проверкой `slots().is_empty()` ниже).
            // RUNAWAY — тоже не отвечает: он бежит (gate bNotRunAway,
            // u/nothing.inc:262).
            if w.units[v].chase.is_some()
                || !w.units[v].search_enemy
                || w.classes[w.units[v].class as usize].bpriest
                || w.units[v].stance == Stance::Runaway
                || w.classes[w.units[v].class as usize].slots().is_empty()
            {
                continue;
            }
            // Гейт по приказу №0 (miscext2.script:483-484) — ТРИ альтернативы,
            // а не одна:
            //
            // ```text
            // приказ №0 = none
            // or (приказ №0 = move и progress = attack)              // :483
            // or ( not bCanHeadShot                                   // :484
            //      and bTrgIsResOrMyBld
            //      and приказ №0 ≠ move and приказ №0 ≠ attackobj )
            // ```
            //
            // `bCanHeadShot := weapkind ∈ {arrow, bullet} и цель не здание`
            // (miscext2.script:334). Отсюда правило, которого нет в
            // `orders.md`: **крестьянин, рубящий лес, отвечает на удар САБЛЕЙ и
            // не отвечает на ВЫСТРЕЛ** (`search-enemy.md` §7.1). Первые две
            // альтернативы у нас закрывает [`seeks`], третью — ветка ниже:
            // «занят ресурсом» = приказ `gainres`.
            let can_headshot = *kind == KIND_ARROW || *kind == KIND_BULLET;
            // `bTrgIsResOrMyBld` (miscext2.script:474-476) — «моя цель (STO) это
            // ресурс либо СВОЁ здание»: у нас это приказы добычи, стройки/
            // ремонта и захода в шахту. Приказы `move` и `attackobj` третья
            // альтернатива исключает явно, и они сюда не попадают по построению.
            let busy_with_work = matches!(
                w.units[v].order,
                Order::Gather { .. } | Order::Build { .. } | Order::GoInside { .. }
            );
            if !seeks(w.units[v].order) && !(busy_with_work && !can_headshot) {
                continue;
            }
            // `приказ №0 ≠ attackobj` — общее условие ОБЕИХ ветвей оригинала
            // (`:483` требует `none`/`move+attack`, `:484` исключает
            // `attackobj` явно). Наш предикат [`seeks`] шире: он пускает и
            // автозахваченный `attackobj`, а с приказом-контратакой это
            // означало бы РОСТ ОЧЕРЕДИ — по приказу на каждое попадание, пока
            // цель вне радиуса. Гейт держит очередь плоской.
            if matches!(w.units[v].order, Order::Attack { .. }) {
                continue;
            }
            // `_unit_CanKill(trgHnd, goHnd)` — жертва отвечает, только если её
            // оружие вообще берёт материал обидчика (miscext2.script:481).
            let material = w.target_material(*atk);
            if !w.classes[w.units[v].class as usize].can_kill(material) {
                continue;
            }
            // Обидчик за стеной/водой — жертва не отвечает (miscext2.script:490).
            let v_region = topo.region_at(w.units[v].pos);
            let a_region = w.target_pos(*atk).and_then(|p| topo.region_at(p));
            if !Topology::same_region(v_region, a_region) {
                continue;
            }
            // `_unit_OrderAttack(жертва, атакующий, bDoFirst=True,
            // bClearOrders=False, bLockTrg=False)` (miscext2.script:494):
            // контратака — это НАСТОЯЩИЙ приказ `attackobj` в ГОЛОВУ очереди, а
            // не «цель на один тик». Именно поэтому крестьянин бросает рубку
            // (приказ `gainres` уезжает в слот 1 со снятым `bexecute`) и
            // возвращается к ней, когда приказ атаки снимется.
            //
            // STO назначит _unit_TryAttack на следующем тике acquire.
            // Новая STO допускает погоню за пределами поиска (unit.script:8099–8100),
            // поэтому установка chase здесь потеряла бы признак новой цели.
            crate::orders::add(
                &mut w.units[v],
                Order::Attack {
                    target: *atk,
                    lock: false,
                },
                false,
                true,
            );
        }
        w.scratch.topology = topo;
    }
    let mut counters = counters;
    counters.clear();
    w.scratch.counters = counters;
}

/// Пометить юнита кандидатом на смерть — зовётся КАЖДЫМ изменением hp юнита
/// (кирпич N-P9, см. [`crate::world::Scratch::hurt_units`]).
///
/// Дешевле, чем кажется: `Vec::push` в переиспользуемый буфер, отбор и
/// сортировка — уже в [`apply_deaths`].
pub(crate) fn mark_hurt_unit(w: &mut World, i: usize) {
    w.scratch.hurt_units.push(i as u32);
}

/// То же для здания.
pub(crate) fn mark_hurt_building(w: &mut World, i: usize) {
    w.scratch.hurt_buildings.push(i as u32);
}

/// Пометить цель любого рода.
pub(crate) fn mark_hurt(w: &mut World, t: Target) {
    match t {
        Target::Unit(id) => mark_hurt_unit(w, id.index as usize),
        Target::Building(id) => mark_hurt_building(w, id.index as usize),
    }
}

/// Павшие юниты по возрастанию индекса — из списка помеченных, а не полным
/// проходом. Порядок обязан совпасть с прежним (free-list детерминирован),
/// поэтому список сортируется и уплотняется.
fn collect_dead_units(w: &mut World, out: &mut Vec<u32>) {
    if !w.scratch.hurt_valid {
        for (i, u) in w.units.iter().enumerate() {
            if u.alive && u.hp <= 0 {
                out.push(i as u32);
            }
        }
        return;
    }
    // Забираем список ЦЕЛИКОМ: пометки, которые придут ниже по фазе (взрывы
    // при сносе), лягут уже в следующий заход — ровно как при полном проходе,
    // который тоже видел только состояние на момент своего вызова.
    let mut hurt = std::mem::take(&mut w.scratch.hurt_units);
    hurt.sort_unstable();
    hurt.dedup();
    debug_assert!(
        w.units
            .iter()
            .enumerate()
            .all(|(i, u)| !(u.alive && u.hp <= 0) || hurt.binary_search(&(i as u32)).is_ok()),
        "список раненых юнитов обязан быть надмножеством павших"
    );
    for &i in hurt.iter() {
        let u = &w.units[i as usize];
        if u.alive && u.hp <= 0 {
            out.push(i);
        }
    }
    hurt.clear();
    w.scratch.hurt_units = hurt;
}

/// То же для зданий.
fn collect_dead_buildings(w: &mut World, out: &mut Vec<u32>) {
    if !w.scratch.hurt_valid {
        for (i, b) in w.buildings.iter().enumerate() {
            if b.alive && b.hp <= 0 {
                out.push(i as u32);
            }
        }
        return;
    }
    let mut hurt = std::mem::take(&mut w.scratch.hurt_buildings);
    hurt.sort_unstable();
    hurt.dedup();
    debug_assert!(
        w.buildings
            .iter()
            .enumerate()
            .all(|(i, b)| !(b.alive && b.hp <= 0) || hurt.binary_search(&(i as u32)).is_ok()),
        "список раненых зданий обязан быть надмножеством павших"
    );
    for &i in hurt.iter() {
        let b = &w.buildings[i as usize];
        if b.alive && b.hp <= 0 {
            out.push(i);
        }
    }
    hurt.clear();
    w.scratch.hurt_buildings = hurt;
}

/// `gc_unit_searchvictimattargetdist = 6` тайлов (`dmscript.global:200`) —
/// радиус поиска новой цели ВОКРУГ ТРУПА для юнита, у которого цель была
/// назначена приказом игрока (`locktarget`, `miscext.script:849`).
pub(crate) fn corpse_search_radius_lock() -> Fx {
    Fx::from_num(6)
}

/// `4 − gc_objectEpsilonDist = 3.75` тайла (`miscext.script:851`,
/// `dmscript.global:817`) — тот же радиус для АВТОЗАХВАЧЕННОЙ цели.
pub(crate) fn corpse_search_radius_auto() -> Fx {
    Fx::from_num(15) / 4
}

/// Объект, на который ссылается приказ (`orders[j].info.trg`,
/// `miscext.script:818-819`). У оригинала `info.trg` — одно поле на все типы
/// приказов, у нас цель лежит в своём варианте [`Order`].
fn order_target_of(order: Order) -> Option<Target> {
    match order {
        Order::Attack { target, .. } => Some(target),
        Order::Build { target, .. } | Order::GoInside { target, .. } => {
            Some(Target::Building(target))
        }
        Order::GoTransport { target, .. } | Order::LeaveTransport { ferry: target, .. } => {
            Some(Target::Unit(target))
        }
        _ => None,
    }
}

/// Ссылается ли приказ именно на `dead`.
fn order_targets(order: Order, dead: Target) -> bool {
    order_target_of(order) == Some(dead)
}

/// Отсев юнита перед разбором очереди и снятием STO (miscext.script:782–800).
///
/// Раньше отсев был один — «есть приказ с целью-объектом», — и дальше очередь
/// разбиралась ПО КАЖДОМУ покойнику тика: в бою это полный проход по всем
/// юнитам, умноженный на число павших (кирпич N-P9). Теперь список павших
/// отсортирован, и один проход по слотам отвечает на оба вопроса сразу.
fn touches_dead(u: &crate::world::Unit, dead: &[Target]) -> bool {
    if u.chase.is_some_and(|t| dead.binary_search(&t).is_ok()) {
        return true;
    }
    for j in 0..crate::orders::len(u) {
        if let Some(t) = order_target_of(crate::orders::slot(u, j)) {
            if dead.binary_search(&t).is_ok() {
                return true;
            }
        }
    }
    false
}

/// `_misc_FixArgLists` (`miscext.script:774-890`) — что делают те, чья цель
/// умерла (зовётся из `_unit_DestroyObj`, `miscext2.script:4248`).
///
/// ```text
/// для каждого объекта, у которого есть приказ с info.trg = goHnd:
///    для j = 11 downto 0, где orders[j].info.trg = goHnd:            // :818-819
///       если j = 0 и ordType = attackobj и я не артиллерия
///          и не peacemode и я playable
///          и ((not gMap.bbattle) or (в ordlist цели < 16)
///             or (мой progress = locktarget)):                       // :843
///             lastsearchenemy := gametime + uniqrnd*0.15 + 0.3       // :845
///             bOrderTryAttack := True
///             fOrderTryAttackRad := locktarget ? 6 : (4 − 0.25)      // :848-851
///       _unit_RemoveOrder(я, j)                                      // :857
///    если bOrderTryAttack и мой материал = body:                     // :867
///       если orders[0] = move → orders[0].bexecute := False          // :869-870
///       newHnd := _unit_SearchVictim(я, 0, rad, bCustom=True,
///                                    custX=goX, custZ=goZ)           // :871
///       если newHnd ≠ 0: _unit_OrderAttack(я, newHnd, True, False, False) // :873
/// ```
///
/// Два неочевидных следствия, ради которых это и переносится:
///
/// 1. **Приказы на покойника снимаются из ВСЕХ слотов сразу**, а не по одному
///    по мере всплытия очереди: Shift-очередь `[атака A, атака A, идти]` после
///    смерти A становится `[идти]` в тот же тик.
/// 2. **Новая цель ищется вокруг ТРУПА, а не вокруг себя** — радиусом 6 тайлов
///    у приказа игрока и 3.75 у автозахвата. Стрелок, потерявший цель в 20
///    тайлах, перекидывается на её соседа, а не на того, кто ближе к нему
///    самому.
///
/// Чего нет: гейт `gMap.bbattle` / «16+ атакующих на цель» (`:843`) — флаг
/// «историческая битва» в скирмише ложен, поэтому условие тождественно
/// истинно (`search-enemy.md` §12 п. 6); `ordlist` целиком принадлежит
/// оригинальной модели STO-списков, которой у нас нет.
fn fix_arg_lists(w: &mut World, dead: &[(Target, V2)]) {
    if dead.is_empty() {
        return;
    }
    let grid = std::mem::take(&mut w.scratch.grid);
    let mut topo = std::mem::take(&mut w.scratch.topology);
    topo.ensure(&w.map);
    // Отсортированный список павших — чтобы отсев юнита стоил один проход по
    // его слотам, а не проход, умноженный на число павших.
    let mut ids: Vec<Target> = dead.iter().map(|&(t, _)| t).collect();
    ids.sort_unstable();
    for i in 0..w.units.len() {
        if !w.units[i].alive || !touches_dead(&w.units[i], &ids) {
            continue;
        }
        for &(target, corpse) in dead {
            // Снятие приказов идёт сверху вниз (`j = 11 downto 0`,
            // miscext.script:818): так индексы ещё не разобранных слотов не
            // едут из-под ног при уплотнении.
            let mut retarget: Option<Fx> = None;
            for j in (0..crate::orders::len(&w.units[i])).rev() {
                let order = crate::orders::slot(&w.units[i], j);
                if !order_targets(order, target) {
                    continue;
                }
                if j == 0 {
                    if let Order::Attack { lock, .. } = order {
                        // Артиллерия у трупа новую цель не ищет (`:843`) —
                        // она просто встаёт. Мирное время тоже гасит поиск.
                        let artillery = w.classes[w.units[i].class as usize].is_artillery();
                        if !artillery && w.units[i].is_playable() && !w.peace_mode() {
                            retarget = Some(if lock {
                                corpse_search_radius_lock()
                            } else {
                                corpse_search_radius_auto()
                            });
                        }
                    }
                }
                crate::orders::remove(&mut w.units[i], j);
            }
            // Цель-покойник в `chase` (наш аналог STO) снимается тут же: всем,
            // у кого покойник был в `stolist`, процедура ставит
            // `_unit_SetSTO(trgHnd, 0)` (miscext.script:788 — ветка хоста,
            // `_unit_SetClientSTO` на `:790` — клиентская).
            if w.units[i].chase == Some(target) {
                // miscext.script:788–795: при снятии STO сбросить artHnd.
                if w.units[i]
                    .art_target
                    .is_some_and(|aim| aim.target == Some(target))
                {
                    w.units[i].art_target = None;
                }
                // Невалидная цель снимает action_attack (miscext.script:306–315).
                // Не переносим незавершённый замах на следующую цель.
                crate::orders::interrupt_attack(&mut w.units[i]);
                w.units[i].chase = None;
            }
            let Some(radius) = retarget else { continue };
            // Следующий самопоиск отодвигается на полный период
            // (`lastsearchenemy := gametime + uniqrnd*0.15 + 0.3`, `:845`).
            // Порядок важен: `:845` стои́т ВЫШЕ гейта по материалу (`:867`),
            // поэтому часы переставляются и тому, кто новую цель искать не
            // станет.
            set_search_delay(&mut w.units[i]);
            // `material = body` (`:867`): корабли, здания и артиллерия
            // (material = iron) новую цель у трупа не ищут.
            if w.classes[w.units[i].class as usize].material != crate::class::MATERIAL_BODY {
                continue;
            }
            // `if orders[0].itype = move then bexecute := False` (`:869-870`) —
            // перезапускается ТОЛЬКО приказ Move: юнит, шедший к убитому,
            // строит путь заново. Добыче и стройке (`Gather`/`Build`) флаг не
            // трогают: их «я уже на месте» сбрасывать не за что.
            if matches!(crate::orders::slot(&w.units[i], 0), Order::Move { .. }) {
                crate::orders::restart_current(&mut w.units[i]);
            }
            if let Some(found) = search_victim_near(w, i, &grid, &topo, corpse, radius) {
                // `_unit_OrderAttack(я, newHnd, bDoFirst=True,
                // bClearOrders=False, bLockTrg=False)` (`:873`): приказ встаёт
                // В ГОЛОВУ очереди и НЕ является lock-target.
                crate::orders::add(
                    &mut w.units[i],
                    Order::Attack {
                        target: found,
                        lock: false,
                    },
                    false,
                    true,
                );
            }
        }
    }
    w.scratch.topology = topo;
    w.scratch.grid = grid;
}

/// `_unit_SearchVictim(goHnd, 0, radius, bCustom = True, custX, custZ)`
/// (`unit.script:5216-5262`) — поиск цели вокруг ПРОИЗВОЛЬНОЙ точки.
///
/// Центр окна ячеек и дистанция считаются от `center`, а не от юнита
/// (`unit.script:5232-5236`, `:5253`), поэтому побеждает ближайший К ТОЧКЕ.
/// Фильтры кандидата — те же, что у обычного скана (`_unit_SearchEnemyInCell`,
/// `unit.script:4879-4889`): жив, не я, враг по маске, `kmask` берёт материал,
/// регион достижим.
fn search_victim_near(
    w: &World,
    i: usize,
    grid: &crate::grid::Grid,
    topo: &Topology,
    center: V2,
    radius: Fx,
) -> Option<Target> {
    let my_owner = w.units[i].owner;
    let class = &w.classes[w.units[i].class as usize];
    if class.slots().is_empty() {
        return None;
    }
    let wrange = crate::upgrade::max_attack_radius_of(w, my_owner, w.units[i].class);
    let is_melee = wrange <= melee_radius();
    let my_region = topo.region_at(w.units[i].pos);
    let r_sq = radius * radius;
    let (cx, cy) = Map::tile_of(center);
    let mut best: Option<(Fx, u32)> = None;
    for r in 0..=radius.ceil().to_num::<i32>() {
        for (tx, ty) in ring_tiles(cx, cy, r) {
            for j in grid.iter_tile(&w.map, tx, ty) {
                if j as usize == i {
                    continue;
                }
                let t = &w.units[j as usize];
                if !t.is_playable() || !w.is_enemy(my_owner, t.owner) {
                    continue;
                }
                // Приём цели — СТРОГО ближе радиуса: `if (dist < r1)`
                // (unit.script:5253), сравниваем квадраты.
                let d2 = (t.pos - center).len_sq();
                // Проверки региона, оружия и линии огня только читают мир.
                // Если кандидат уже проигрывает допустимой цели, они не
                // изменят выбор. При равной дистанции важен индекс юнита.
                if d2 >= r_sq || best.is_some_and(|b| (d2, j) >= b) {
                    continue;
                }
                if !w.classes[w.units[i].class as usize]
                    .can_kill(w.classes[t.class as usize].material)
                {
                    continue;
                }
                if !region_reachable(w, i, topo, my_region, is_melee, wrange, t.pos)
                    || !super::acquire::open_candidate(
                        w,
                        i,
                        Target::Unit(UnitId {
                            index: j,
                            generation: t.generation,
                        }),
                        t.pos,
                    )
                {
                    continue;
                }
                best = Some((d2, j));
            }
        }
    }
    best.map(|(_, j)| {
        Target::Unit(UnitId {
            index: j,
            generation: w.units[j as usize].generation,
        })
    })
}

/// Тайлы кольца Чебышёва радиуса `r` вокруг (cx, cy); r == 0 — сам тайл.
/// Без аллокаций. Порядок обхода произволен: потребитель обязан выбирать
/// минимум по (dist², индекс), а не полагаться на порядок.
pub(super) fn ring_tiles(cx: i32, cy: i32, r: i32) -> impl Iterator<Item = (i32, i32)> {
    debug_assert!(r >= 0);
    let horizontal = (cx - r..=cx + r).flat_map(move |x| {
        let top = std::iter::once((x, cy - r));
        let bottom = (r > 0).then_some((x, cy + r));
        top.chain(bottom)
    });
    let vertical = (cy - r + 1..=cy + r - 1).flat_map(move |y| [(cx - r, y), (cx + r, y)]);
    horizontal.chain(vertical)
}
