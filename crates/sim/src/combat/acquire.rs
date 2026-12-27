//! Выбор цели: скан решётки по часам самопоиска, выбор ствола под цель и
//! перевод юнита в приказ атаки объекта или обстрела точки.

use super::deaths::ring_tiles;
use super::priest::acquire_priest;
use super::range::{region_reachable, seeks};
use super::*;
use crate::topology::Topology;

/// gc_unit_runawaydelay = 1.3 с (dmscript.global:198; unit.script:8156–8158).
pub(crate) const RUNAWAY_DELAY_TICKS: u8 = (crate::TICK_RATE * 13 / 10) as u8;

/// Выбор и валидация боевых целей; выставляет `unit.chase`.
///
/// Скан решётки делается не каждый тик, а по часам самопоиска юнита
/// (`TObj.lastsearchenemy`, `units/unit.inc/nothing.inc:171-177`): период
/// `uniqrnd·0.15 + 0.3` с = 6/8/10 наших тиков ([`search_period_ticks`]).
/// Всё детерминированно: и период, и фаза — функции состояния мира.
pub(crate) fn acquire(w: &mut World) {
    let grid = std::mem::take(&mut w.scratch.grid);
    // ЧАСЫ САМОПОИСКА тикают ВЫШЕ всех гейтов — включая мирное время.
    // В оригинале `lastsearchenemy := gametime + searchdeltastep`
    // (`nothing.inc:177`) стои́т ДО проверки `not gbool_editor_peacemode`
    // (`:181`), поэтому за перемирие армия расфазируется, и к первому боевому
    // тику юниты ищут врага вразнобой. Если заморозить часы на время
    // перемирия (как делал круг 1 этого пакета), все они «проснутся» одним
    // тиком: синхронный залп и пик бюджета на ровном месте.
    let mut due_flags = std::mem::take(&mut w.scratch.search_due);
    due_flags.clear();
    due_flags.resize(w.units.len(), false);
    for (i, due) in due_flags.iter_mut().enumerate() {
        if !w.units[i].is_playable() {
            continue;
        }
        let u = &mut w.units[i];
        // nothing.inc:170–174: остаток строго больше 0.45 с обнуляется
        // только при текущем приказе none или move (dmscript.global:630–631).
        // Обычный период после поиска хранится как P − 1 и не превышает 9.
        const CUTOFF_TICKS: u16 = (crate::TICK_RATE * 45 / 100) as u16;
        if u.search_timer == 0
            || (u.search_timer > CUTOFF_TICKS
                && matches!(u.order, Order::Idle | Order::Move { .. }))
        {
            set_search_delay(u);
            *due = true;
        } else {
            u.search_timer -= 1;
        }
    }
    // Мирное время (`gbool_peacemode`) — ТЕРРИТОРИАЛЬНОЕ правило, а не общий
    // запрет войны (спека `match-options.md` §2.4):
    //
    // * приказ «атаковать объект» не даёт цели НИ НА ЧЬЕЙ земле — единственный
    //   запрет без географии (`_misc_FixArgLists`, miscext.script:843);
    // * автопоиск гейтится ячейкой скан-сетки в ДВУХ местах сразу
    //   (`_unit_SearchEnemyScanCells`, unit.script:5148 и :5171): годной должна
    //   быть и своя ячейка, и ячейка кандидата.
    let peace = w.peace_mode();
    // Маска врагов по владельцу — `gPlayer[pl].enemyplmask` оригинала
    // (`unit.script:5162`). Считается один раз на заход и служит тем же
    // целям: сравнить с маской ячейки ДО того, как её раскрывать.
    // Материалы ВСЕХ классов зданий одной маской. Если юнит не может убить
    // ни один из них, проход по зданиям не нужен вовсе — это тот же приём
    // «спросить маской до перебора», что и у ячейки (`_unit_CanKill`,
    // unit.script:7332). Пехота зданий не атакует НИКОГДА, а перебирала их
    // каждый свой заход поиска.
    let building_materials = w
        .building_classes
        .iter()
        .fold(0, |m, bc| m | crate::class::mmask(bc.material));
    let mut enemy_mask = [0u16; crate::world::MAX_PLAYERS];
    for (o, m) in enemy_mask.iter_mut().enumerate() {
        for e in 0..crate::world::MAX_PLAYERS {
            if w.is_enemy(o as u8, e as u8) {
                *m |= 1u16 << e;
            }
        }
    }
    // Регионы топологии — для гейта «рукопашник не берёт цель за стеной»
    // (unit.script:4889). Derived-данные: строятся лениво под текущую карту,
    // как flow field. Забираем из Scratch тем же паттерном, что и решётку.
    let mut topo = std::mem::take(&mut w.scratch.topology);
    topo.ensure(&w.map);
    let mut scan = std::mem::take(&mut w.scratch.scan_grid);
    let mut scan_ready = false;
    let mut march = super::march::Search::default();
    for i in 0..w.units.len() {
        if !w.units[i].is_playable() {
            continue;
        }
        // Часы уже оттикали выше; здесь только «пришло ли моё окно».
        let due = due_flags.get(i).copied().unwrap_or(false);
        // Стойка RUNAWAY: юнит не приобретает и не держит боевую цель — он
        // отходит (движение уводит его от врага). Соответствует гейту
        // `bNotRunAway` (u/nothing.inc:262): в отходе поиск не запускается.
        if w.units[i].stance == Stance::Runaway {
            w.units[i].chase = None;
            continue;
        }
        let my_owner = w.units[i].owner;
        let my_pos = w.units[i].pos;
        // `searchradius` объекта и `_unit_GetMaxAttackRadius` по ВСЕМ стволам
        // (unit.script:288-311): «на сколько достаю» — это максимум по слотам,
        // а не дальность одного «главного» оружия.
        let weapon = {
            let c = &w.classes[w.units[i].class as usize];
            (!c.slots().is_empty()).then(|| {
                (
                    c.search_radius(),
                    // `_unit_GetMaxAttackRadius` читает `objbase.weapon[i].
                    // radiusmax` (unit.script:304), то есть с апгрейдами;
                    // `searchradius` — из `objprop`, апгрейд его не трогает.
                    crate::upgrade::max_attack_radius_of(w, my_owner, w.units[i].class),
                )
            })
        };
        // `objprop.bpriest` — вся ветка поиска у него своя (`scanmode = 1`).
        let priest = w.classes[w.units[i].class as usize].bpriest;
        let water = w.class_of(&w.units[i]).is_water();
        if water
            && due
            && weapon.is_some()
            && w.units[i].search_enemy
            && (!peace || w.peace_cell_ok(my_owner, my_pos))
        {
            super::ships::search(w, i, &mut scan, &mut scan_ready);
        }

        // Явный приказ «атаковать вот эту цель» (`gc_obj_order_type_attackobj`).
        // Цель задана ПРИКАЗОМ, а не поиском, поэтому вся машинерия поиска и
        // гистерезиса ниже к ней не относится.
        if let Order::Attack { target, lock } = w.units[i].order {
            // Под перемирием `bOrderTryAttack` не выставляется вовсе
            // (miscext.script:843): приказ ДЕРЖИТСЯ, но цели по нему нет, и он
            // оживает сам в момент истечения (спека §9.6).
            if peace {
                continue;
            }
            match weapon {
                Some(_) => attack_order(w, i, &topo, target, lock, priest),
                // Исполнять приказ нечем: `_unit_GetWeaponToAttackIndex` не
                // выберет ствола, `_unit_TryAttack` вернёт `targetnotvalid`, и
                // приказ снимается (unit.script:8168-8175).
                None => {
                    crate::orders::finish(&mut w.units[i]);
                    w.units[i].chase = None;
                }
            }
            continue;
        }

        // Приказ «обстрел точки» (`gc_obj_order_type_attackpoint`,
        // `_unit_TryAttackPoint`, unit.script:7514-7765). Цели у него нет
        // вовсе: диспетчер обнуляет STO на каждом заходе (`if not bExecute
        // then _unit_SetSTO(hnd, 0)`, miscext.script:353-354), поэтому
        // автозахваченная цель приказом ГАСИТСЯ, а не соревнуется с ним.
        if let Order::AttackPoint { point } = w.units[i].order {
            w.units[i].chase = None;
            // `if (TObj(pobj).bsearchenemy)` (`:7521`) охраняет всю функцию, а
            // else-ветка СНИМАЕТ приказ (`:7754-7757`): кнопка «Не атаковать»
            // отменяет обстрел точки. Перемирия в этой ветке нет — оригинал
            // гейтит перемирием автопоиск и приказ `attackobj`, а обстрел
            // точки идёт как есть; за него отвечает правило урона по своей
            // земле (`peace_damage`, `match-options.md` §2.4).
            if !w.units[i].search_enemy {
                crate::orders::finish(&mut w.units[i]);
                continue;
            }
            if !attack_clip_blocks_move(w, i) {
                attack_point_order(w, i, point);
            }
            continue;
        }

        // Без оружия юнит не воюет; chase у него появиться и не мог.
        let Some((detect, wrange)) = weapon else {
            continue;
        };

        // «Не атаковать» (`bsearchenemy = False`): весь блок поиска врага
        // пропускается (`units/unit.inc/nothing.inc:181`). Уже назначенная
        // цель при этом не проверяется и не сбрасывается — её снимает сама
        // команда `SearchEnemy`.
        if !w.units[i].search_enemy {
            continue;
        }

        // Священник ищет не врага, а СВОЕГО РАНЕНОГО — отдельная ветка целиком
        // (`scanmode = 1`, unit.script:5488-5489).
        if priest {
            acquire_priest(w, i, &grid, &topo, peace, due, detect);
            continue;
        }

        // Дисциплина: одиночный standground либо член не-агрессивного отряда
        // держит позицию — цель годится только в пределах оружия.
        let squad_ix = w.units[i].squad.map(|s| s as usize);
        let squad_gate = squad_ix.is_some_and(|s| w.squads[s].alive && !w.squads[s].aggressive);
        let stand = holds_position(&w.units[i]);
        let gated = stand || squad_gate;

        // Регион-гейт и стойка GUARD. `bmelee := maxRad <= 3.5`
        // (unit.script:4868), где `maxRad` = `max_attack_radius` = `wrange`;
        // `my_region` — регион своей полуклетки.
        let is_melee = wrange <= melee_radius();
        let my_region = topo.region_at(my_pos);
        // «В охране» — стойка ЛИБО приказ `gc_obj_order_type_guard`.
        //
        // У оригинала кэпы читают РАЗНЫЕ слоты, и оба индекса верны:
        // поиск — `orders[0].itype = guard` (unit.script:5473), погоня —
        // `orders[1].itype = guard` (`:8085`). Разница не опечатка, а
        // следствие автозахвата: `_unit_DoSearchVictim` ставит приказ атаки
        // ПЕРВЫМ (`_unit_OrderAttack(..., bDoFirst = True, ...)`, `:7340`), а
        // `bDoFirst` сдвигает текущий приказ в слот 1 (`_unit_OrdersOffset`,
        // `:4320-4327`). То есть в момент ПОИСКА охрана лежит в слоте 0, а в
        // момент ПОГОНИ — в слоте 1, под приказом атаки; тем же порядком
        // пользуется `_unit_IsGuard` (`:3491-3505`), который сканирует всю
        // очередь и не даёт снять атаку охраннику (`:7337`).
        //
        // У нас автозахваченная цель живёт в `Unit::chase`, а приказ остаётся
        // `Order::Guard`, поэтому одно условие ниже — точный аналог ОБОИХ:
        // `orders[0] = guard` на поиске и `orders[1] = guard` на погоне.
        // Краевой случай сходится тоже: shift-очередь `[move, guard]` у
        // оригинала даёт `orders[0] = move` (кэпов нет), у нас `order =
        // Move` (кэпов нет).
        let guarding =
            w.units[i].stance == Stance::Guard || matches!(w.units[i].order, Order::Guard { .. });
        let guard_melee = guarding && is_melee;

        // Валидация существующей цели: жива, враг, оружие годно. Ограничение
        // поиска применяется при сближении; стабильный конец пути допускает
        // более дальнюю погоню (unit.script:8088–8100).
        if let Some(tid) = w.units[i].chase {
            // GUARD режет погоню рукопашника до 3.75 тайла (unit.script:8085).
            let base_lim = if gated { wrange } else { detect };
            let lim = if guard_melee {
                base_lim.min(guard_chase_radius())
            } else {
                base_lim
            };
            let valid = w.target_playable(tid)
                && w.target_owner(tid)
                    .is_some_and(|owner| w.is_enemy(my_owner, owner));
            if valid && attack_clip_blocks_move(w, i) {
                continue;
            }
            if valid {
                if let Some((pos, (slot, wp))) = w
                    .target_pos(tid)
                    .and_then(|pos| weapon_for_target(w, i, tid, pos).map(|wp| (pos, wp)))
                {
                    let delta = pos - my_pos;
                    let far = out_of_max_range(delta, effective_range(w, i, tid, pos, &wp));
                    let close = delta.len_sq() < wp.range_min * wp.range_min;
                    if !gated && far && !pursue(w, i, &topo, tid, pos, wp.range_max, Some(lim)) {
                        crate::movement::cancel_chase(w, i);
                        continue;
                    }
                    if !gated || (!far && !close) {
                        w.units[i].weapon_slot = slot;
                        continue;
                    }
                }
            }
            crate::movement::cancel_chase(w, i);
        }

        // На воде нет запасного поиска по курсу (nothing.inc:194,268–353).
        if water || !seeks(w.units[i].order) {
            continue;
        }
        // Период самопоиска — `uniqrnd·0.15 + 0.3` с (`nothing.inc:176`),
        // то есть 6/8/10 наших тиков ([`search_period_ticks`]). До пакета
        // N-K5 здесь стоял наш собственный троттлинг `(tick + index) % 8`.
        if !due {
            continue;
        }
        // Гейт СВОЕЙ ячейки: `_unit_SearchEnemyScanCells` целиком стоит под
        // `_misc_IsCorrectScanCellOwner(TObj.pl, TObj.scanGridX, TObj.scanGridY)`
        // (unit.script:5148). Юнит, зашедший в мирное время на чужую землю, не
        // видит НИКОГО — ни у себя за спиной, ни перед собой.
        if peace && !w.peace_cell_ok(my_owner, my_pos) {
            continue;
        }

        // Радиус поиска: standground — не дальше оружия; отряд без
        // aggressive: стоящий ищет полным радиусом (успех включит
        // aggressive), идущий — только в упор.
        let mut search = if stand {
            detect.min(wrange)
        } else if squad_gate {
            let moving = squad_ix.is_some_and(|s| w.squads[s].moving);
            if moving {
                detect.min(wrange)
            } else {
                detect
            }
        } else {
            detect
        };
        // GUARD режет поиск рукопашника до 2.5 тайла (unit.script:5473-5474).
        // Стрелка не касается: `guard_melee` требует `maxRad <= 3.5`.
        if guard_melee {
            search = search.min(guard_search_radius());
        }
        let player_march =
            matches!(w.units[i].order, Order::Move { attack: true, .. }) && !w.is_bot(my_owner);
        let march_shooter = player_march && !is_melee && !w.class_of(&w.units[i]).is_artillery();
        // unit.script:5462–5474: для полного поиска на марше порог
        // проверяется по m. Короткое кольцо проверяет свой верх в march.rs.
        let height_gate = if march_shooter {
            w.class_of(&w.units[i]).min_attack_radius()
        } else {
            search
        };
        let search = search + search_height_bonus(w.map.height_at(my_pos), height_gate);
        // nothing.inc:194–207,258–263: у игрока на марше поиск только
        // без текущего действия и STO. Дальняя артиллерия ищет отдельно.
        if march_shooter && crate::grid::ScanGrid::ring_radius(search) <= 5 {
            if w.units[i].attack_state.is_some() {
                continue;
            }
            if !scan_ready {
                scan.rebuild(&w.map, &w.units, &w.buildings);
                scan_ready = true;
            }
            let enemies = enemy_mask[my_owner as usize];
            match march.choose(w, i, &scan, &topo, enemies, search) {
                Some(super::march::Choice::Attack(target)) => {
                    crate::orders::add(
                        &mut w.units[i],
                        Order::Attack {
                            target,
                            lock: false,
                        },
                        false,
                        true,
                    );
                    attack_order(w, i, &topo, target, false, false);
                    if let Some(s) = squad_ix.filter(|&s| w.squads[s].alive) {
                        w.squads[s].aggressive = true;
                    }
                }
                Some(super::march::Choice::Retreat(point)) => run_away(w, i, point),
                Some(super::march::Choice::Alert) => {
                    if let Some(s) = squad_ix {
                        w.squads[s].aggressive = true;
                    }
                }
                None => {}
            }
            continue;
        }
        // Скан решётки кольцами Чебышёва от своего тайла до ceil(search).
        // Ранний выход: после первого кольца с валидным кандидатом
        // досматриваем ещё одно (юнит из кольца r+1 евклидово может быть
        // ближе юнита из кольца r) и останавливаемся.
        let search_sq = search * search;
        let (cx, cy) = Map::tile_of(my_pos);
        let ring_max = search.ceil().to_num::<i32>();
        let mut best: Option<(Fx, u32)> = None;
        let direct = w
            .class_of(&w.units[i])
            .slots()
            .iter()
            .any(|wp| crate::terrain_fire::immediate(w, wp));
        let mut found_ring: Option<i32> = None;
        // ГЕЙТ МАСКИ (`_misc_ScanGridCellDataCheckNeeded`, misc.script:6606):
        // если во всём окне поиска нет НИ ОДНОГО врага, кольца обходить
        // незачем — результат заведомо `best = None`. Именно этим оригинал и
        // держит тысячи юнитов: он смотрит 8×8 ячеек, а не 29×29 тайлов, и
        // юнит в тылу платит за поиск копейки. Итог побитово тот же: мы
        // пропускаем только тайлы, в которых кандидатов нет вовсе.
        let mine = enemy_mask
            .get(my_owner as usize)
            .copied()
            .unwrap_or(u16::MAX);
        let window =
            grid.owners_in_window(cx - ring_max, cy - ring_max, cx + ring_max, cy + ring_max);
        let scan = window & mine != 0;
        for r in 0..=ring_max {
            if !scan {
                break;
            }
            if found_ring.is_some_and(|fr| r > fr + 1) {
                break;
            }
            let mut ring_has_candidate = false;
            for (tx, ty) in ring_tiles(cx, cy, r) {
                for j in grid.iter_tile(&w.map, tx, ty) {
                    // Сам себе не кандидат: `(trgHnd<>goHnd)`
                    // (unit.script:4879). Проверка ЯВНАЯ, а не «другой
                    // владелец»: в маске врагов может стоять собственный бит
                    // (слот наёмника, см. `player::setup_teams`), и тогда
                    // юнит выбрал бы целью себя.
                    if j as usize == i {
                        continue;
                    }
                    let t = &w.units[j as usize];
                    // Кандидат годится, только если он ВРАГ по маске: союзник
                    // (общая team) целью не становится (unit.script:4940,
                    // `enemyplmask and myplmask(кандидата) <> 0`).
                    if !t.alive || !w.is_enemy(my_owner, t.owner) {
                        continue;
                    }
                    if !w.class_of(&w.units[i]).can_kill(w.class_of(t).material) {
                        continue;
                    }
                    let d2 = (t.pos - my_pos).len_sq();
                    if d2 > search_sq {
                        continue;
                    }
                    // Гейт ЯЧЕЙКИ КАНДИДАТА: тот же предикат на каждой
                    // просматриваемой ячейке (unit.script:5171). В мирное время
                    // цель ищется только на своей и ничейной земле.
                    if peace && !w.peace_cell_ok(my_owner, t.pos) {
                        continue;
                    }
                    // Регион-гейт (unit.script:4889): рукопашник — только своя
                    // область; стрелок — ещё и чужая, если достаёт оружием.
                    if !region_reachable(w, i, &topo, my_region, is_melee, wrange, t.pos) {
                        continue;
                    }
                    let better = match best {
                        None => true,
                        Some(b) => (d2, j) < b,
                    };
                    if better {
                        if direct
                            && !open_candidate(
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
                        ring_has_candidate = true;
                        best = Some((d2, j));
                    }
                }
            }
            if ring_has_candidate && found_ring.is_none() {
                found_ring = Some(r);
            }
        }
        // Здания как цели автопоиска. Гейт — `_unit_CanKill`
        // (unit.script:7332): у пехоты в `kmask` материала `building` нет,
        // поэтому дом или башню она сама не атакует НИКОГДА; пушка и башня —
        // атакуют (`building-combat.md` §4.1). `attmask` в `kmask` намеренно
        // не входит (unit.script:2603-2606), поэтому лучник огненной стрелой
        // здание сам не ищет.
        //
        // Зданий на карте на порядки меньше юнитов, поэтому линейный проход
        // дешевле решётки; в решётке зданий нет вовсе.
        // Цена: проход по зданиям делается только за теми юнитами, которые
        // прошли троттлинг (раз в 8 тиков), и только если здания вообще есть.
        // При 20k юнитов и сотне зданий это 2500·100 сравнений за тик —
        // мерить, когда появится матч с сотней зданий (см. `ya2-damage.md` §9).
        let kmask = w.classes[w.units[i].class as usize].kmask;
        let mut best_building: Option<(Fx, u32)> = None;
        if kmask & building_materials != 0 && !w.buildings.is_empty() {
            for b in 0..w.buildings.len() {
                let bu = &w.buildings[b];
                if !bu.alive || !w.is_enemy(my_owner, bu.owner) {
                    continue;
                }
                let bc = &w.building_classes[bu.class as usize];
                if kmask & crate::class::mmask(bc.material) == 0 {
                    continue;
                }
                let d2 = (bu.pos() - my_pos).len_sq();
                if d2 > search_sq {
                    continue;
                }
                // Тот же гейт ячейки, что и у юнита-кандидата: в мирное время
                // чужая земля для поиска закрыта (unit.script:5171).
                if peace && !w.peace_cell_ok(my_owner, bu.pos()) {
                    continue;
                }
                // Тот же регион-гейт, что и для юнитов: пушка достаёт здание
                // через стену (стрелок), рукопашник за стеной — нет.
                if !region_reachable(w, i, &topo, my_region, is_melee, wrange, bu.pos()) {
                    continue;
                }
                let better = match best_building {
                    None => true,
                    Some(prev) => (d2, b as u32) < prev,
                };
                if better
                    && (!direct
                        || open_candidate(
                            w,
                            i,
                            Target::Building(crate::building::BuildingId {
                                index: b as u32,
                                generation: bu.generation,
                            }),
                            bu.pos(),
                        ))
                {
                    best_building = Some((d2, b as u32));
                }
            }
        }

        // Юнит и здание сравниваются по той же дистанции; при равенстве
        // побеждает ЮНИТ — иначе выбор зависел бы от того, в каком массиве
        // лежит объект, а не от расстояния.
        let chosen = match (best, best_building) {
            (Some((ud2, j)), bb) if bb.is_none_or(|(bd2, _)| ud2 <= bd2) => {
                Some(Target::Unit(UnitId {
                    index: j,
                    generation: w.units[j as usize].generation,
                }))
            }
            (_, Some((_, b))) => Some(Target::Building(crate::building::BuildingId {
                index: b,
                generation: w.buildings[b as usize].generation,
            })),
            _ => None,
        };
        // miscext.script:7–53: у движущегося отряда первый успешный
        // поиск в пределах оружия только включает агрессию.
        if player_march && squad_gate && chosen.is_some() {
            if let Some(s) = squad_ix.filter(|&s| w.squads[s].moving) {
                w.squads[s].aggressive = true;
                continue;
            }
        }
        let chosen = chosen.or_else(|| {
            if player_march {
                squad_fallback(w, i)
            } else {
                None
            }
        });
        if let Some(t) = chosen {
            // Новая STO. Конец марша не относится к погоне (unit.script:8094–8100).
            w.units[i].track_end = None;
            w.units[i].chase = Some(t);
            // Юнит пошёл в бой — оружие в руках (`weapontag := wtag`,
            // unit.script:8145).
            w.units[i].weapon_ready = true;
            // Успешный поиск члена отряда включает отрядную агрессию.
            if let Some(s) = squad_ix {
                if w.squads[s].alive {
                    w.squads[s].aggressive = true;
                }
            }
        }
    }
    w.scratch.topology = topo;
    w.scratch.scan_grid = scan;
    w.scratch.grid = grid;
    w.scratch.search_due = due_flags;
    select_slots(w);
}

/// unit.script:7141–7170. Первый при равенстве в обратном порядке.
/// Вызывается только после пустого поиска, поэтому первый Alert сохраняется.
pub(super) fn squad_fallback(w: &mut World, i: usize) -> Option<Target> {
    let s = w.units[i].squad? as usize;
    let sq = &w.squads[s];
    if !sq.alive || !sq.aggressive {
        return None;
    }
    // unit.script:7145–7165. Наличие атаки у товарища сохраняет агрессию
    // даже при закрытой для этого бойца линии огня.
    let mut attacking = false;
    let target = sq
        .soldiers
        .iter()
        .copied()
        .chain([sq.officer, sq.drummer].into_iter().flatten())
        .rev()
        .filter_map(|id| {
            let ally = w.unit(id)?;
            if w.class_of(ally).bpriest {
                return None;
            }
            match ally.order {
                Order::Attack { target, .. } => Some(target),
                // У рукопашника автозахват хранится в chase.
                _ => ally.chase,
            }
        })
        .filter_map(|target| {
            let pos = w.target_pos(target)?;
            attacking = true;
            if !open_candidate(w, i, target, pos) {
                return None;
            }
            Some(((pos - w.units[i].pos).len_sq(), target))
        })
        .min_by_key(|&(d2, _)| d2)
        .map(|(_, target)| target);
    if !attacking {
        w.squads[s].aggressive = false;
    }
    target
}

/// `gc_scangrid_size = 4` (dmscript.global:55) — сторона ЯЧЕЙКИ скан-сетки в
/// тайлах. Наша решётка боя однотайловая, поэтому ячейку оригинала мы собираем
/// из 4×4 тайлов: без этого «случайный объект ячейки» терял бы смысл.
pub(super) const SCAN_CELL_TILES: i32 = 4;

/// `cLongRangeTryNum = 6*3 = 18` (`unit.script:5454`) — сколько СЛУЧАЙНЫХ
/// ячеек скан-сетки просматривает один заход дальнего поиска. Комментарий
/// оригинала объясняет тройку: «cossacks make search every frame with 32 fps,
/// C3 unit have 100ms statemachine progress time».
pub(super) const LONG_RANGE_TRY_NUM: u32 = 18;

/// Выбор ствола под текущую цель — `_unit_TryAttack:7852-7915` через
/// [`crate::class::select_weapon`].
///
/// Стоит между выбором цели и движением, потому что дистанцию остановки задаёт
/// `radiusmax` ВЫБРАННОГО ствола: пушка, взявшая картечь, обязана подойти на
/// 8.4 тайла, хотя ядром достаёт на 40.5 (`weapon-slots.md` §4.5). Расхождение
/// с оригиналом на один тик движения (0.05 тайла) осознанное: у оригинала
/// выбор и движение живут в одной процедуре, у нас — в двух фазах.
fn select_slots(w: &mut World) {
    for i in 0..w.units.len() {
        if !w.units[i].is_playable() {
            continue;
        }
        let Some(tid) = w.units[i].chase else {
            continue;
        };
        let Some(tpos) = w.target_pos(tid) else {
            continue;
        };
        if attack_clip_blocks_move(w, i) {
            continue;
        }
        if let Some((s, wp)) = weapon_for_target(w, i, tid, tpos) {
            w.units[i].weapon_slot = s;
            if !matches!(w.units[i].order, Order::Attack { .. }) && !w.class_of(&w.units[i]).bpriest
            {
                let close = (tpos - w.units[i].pos).len_sq() < wp.range_min * wp.range_min;
                // Та же дисциплина автоматической цели, что и в acquire:
                // строй без aggressive не должен сам выдать приказ отхода.
                let squad_gate = w.units[i].squad.is_some_and(|s| {
                    let squad = &w.squads[s as usize];
                    squad.alive && !squad.aggressive
                });
                let stand = squad_gate || holds_position(&w.units[i]);
                let far =
                    out_of_max_range(tpos - w.units[i].pos, effective_range(w, i, tid, tpos, &wp));
                if stand && (close || far) {
                    crate::movement::cancel_chase(w, i);
                } else {
                    prepare_chase(w, i, tid, tpos, close, stand);
                }
            }
        } else {
            // weapon = -1: unit.script:8168–8175.
            crate::movement::cancel_chase(w, i);
        }
    }
}

pub(super) fn weapon_for_target(
    w: &World,
    i: usize,
    target: Target,
    pos: V2,
) -> Option<(u8, crate::class::WeaponClass)> {
    let u = &w.units[i];
    let c = w.class_of(u);
    let bonus = height_range_bonus(
        w.map.height_at(u.pos),
        w.map.height_at(pos),
        c.is_artillery(),
    );
    let slots = crate::upgrade::slots_of(w, u.owner, u.class);
    let slot = crate::class::select_weapon(
        &slots,
        crate::class::mmask(w.target_material(target)),
        c.kmask,
        (pos - u.pos).len(),
        bonus,
        false,
    )?;
    Some((slot as u8, slots[slot].clone()))
}

/// Только автопоиск. Явный приказ сохраняет цель до проверки на ударе.
pub(super) fn open_candidate(w: &World, i: usize, target: Target, pos: V2) -> bool {
    weapon_for_target(w, i, target, pos)
        .is_some_and(|(slot, wp)| !crate::terrain_fire::unit_blocked(w, i, slot, &wp, pos, false))
}

/// unit.script:8035. Приказ движения в одном из первых двух слотов
/// разрешает подход. Сам флаг bstandground при этом запрещает пересчёт STP.
fn holds_position(u: &crate::world::Unit) -> bool {
    u.stand_ground
        && !matches!(u.order, Order::Move { .. })
        && !matches!(crate::orders::slot(u, 1), Order::Move { .. })
}

/// unit.script:8041–8067, dmscript.global:817. Порог пересчёта STP
/// зависит от расстояния до цели, а не от длины оставшегося пути.
fn refresh_stp(distance: Fx, displacement_sq: Fx) -> bool {
    let limit = if distance > Fx::from_num(10) {
        distance / 5
    } else if distance > Fx::from_num(5) {
        distance / 4
    } else if distance > Fx::from_num(3) {
        distance / 7
    } else {
        Fx::ONE / 2
    }
    .min(Fx::from_num(4));
    displacement_sq > limit * limit
}

/// unit.script:8035–8068,8088–8147. У нас track_end служит также
/// приближением сохранённой STP. Сначала сравниваем, затем меняем путь.
fn pursue(
    w: &mut World,
    i: usize,
    topo: &Topology,
    target: Target,
    pos: V2,
    range: Fx,
    search: Option<Fx>,
) -> bool {
    let u = &w.units[i];
    let distance_sq = (pos - u.pos).len_sq();
    let new_target = u.chase != Some(target);
    if w.class_of(u).is_water() {
        return new_target
            || search.is_none_or(|limit| distance_sq <= limit * limit)
            || matches!(target, Target::Building(_))
            || target
                .unit()
                .and_then(|id| w.unit(id))
                .is_some_and(|t| !t.walking);
    }
    let old = if new_target { None } else { u.track_end };
    if let Some(end) = old {
        if matches!(target, Target::Building(_))
            || u.stand_ground
            || (u.walking && !refresh_stp((pos - u.pos).len(), (end - pos).len_sq()))
        {
            return true;
        }
    }
    let Some(stp) = crate::movement::chase_destination(w, topo, i, target, pos, range) else {
        return false;
    };
    // При пустом треке принимаем первую доступную точку. В оригинале
    // индекс −1 не заполняет координаты (cossacks.exe:0x0064da04).
    if let Some(end) = old {
        // Половина gc_objectEpsilonDist, unit.script:8095–8100,8134–8147.
        if (end - stp).len_sq() <= Fx::ONE / 64 {
            return true;
        }
        if search.is_some_and(|limit| distance_sq > limit * limit) {
            return false;
        }
    }
    w.units[i].track_end = Some(stp);
    true
}

fn prepare_chase(w: &mut World, i: usize, target: Target, pos: V2, close: bool, stand: bool) {
    // unit.script:8152–8153; gc_unit_runawaydelay=1.3 (dmscript.global:198).
    if close
        && !stand
        && can_retreat(w.units[i].stand_ticks)
        && crate::upgrade::speed_of(w, w.units[i].owner, w.units[i].class) > Fx::ZERO
    {
        // Автозахват в проекте не всегда представлен приказом Attack.
        // Сохраняем его перед отходом, чтобы исполнение возобновилось.
        if !matches!(w.units[i].order, Order::Attack { .. }) {
            crate::orders::add(
                &mut w.units[i],
                Order::Attack {
                    target,
                    lock: false,
                },
                false,
                true,
            );
        }
        crate::orders::interrupt_attack(&mut w.units[i]);
        w.units[i].chase = None;
        run_away(w, i, pos);
    }
}

pub(super) fn can_retreat(stand_ticks: u8) -> bool {
    stand_ticks == 0 || stand_ticks > RUNAWAY_DELAY_TICKS
}

/// Исполнение приказа `attackobj` в фазе выбора цели: цель приказа становится
/// `chase` без всякого поиска, а сам приказ снимается ровно в тех случаях, в
/// которых его снимает `_unit_TryAttack`.
///
/// 1. **Цель невалидна** (мертва, спрятана внутри здания, перестала быть
///    врагом) → приказ снимается, юнит переходит к следующему в очереди
///    (`miscext.script:307-315`, `unit.script:8387-8399`). Оригинал при
///    `bsearchenemy = True` пробует найти новую цель у трупа
///    (`_unit_SearchVictimOnProgress`, `:8409`) — у нас это делает обычный
///    автозахват со следующего тика.
/// 2. **`bstandground` и цель вне дальности оружия** → приказ снимается, юнит
///    остаётся стоять (`bStandGround` при `not bDistanceOk`,
///    `unit.script:8155-8163`). Заметить это можно только переключив «держать
///    позицию» ПОСЛЕ приказа: сам приказ атаки флаг снимает
///    (`player.script:1404`, `1412`).
/// 3. **Не lock-target и цель вне окна и дальше `searchradius`** → приказ
///    может сниматься, если конец пути изменился (`unit.script:8088–8118`). У приказа игрока
///    (`lock = true`) предела нет вовсе — это и есть та разница, ради которой
///    в оригинале заведён `bLockTrg`.
///
/// Пункт 3 чинит долг пакета Я3 «мортира роняет даже явную цель»: у мортиры
/// `searchradius = 0` (`unit.script:1781`), и цель, назначенная игроком,
/// раньше сбрасывалась гистерезисом `2×detect = 0` на первом же тике.
fn attack_order(
    w: &mut World,
    i: usize,
    topo: &Topology,
    target: Target,
    lock: bool,
    priest: bool,
) {
    let my_owner = w.units[i].owner;
    let my_pos = w.units[i].pos;
    let valid = w
        .target_owner(target)
        .zip(w.target_pos(target))
        .filter(|_| w.target_playable(target))
        // Гейт цели у священника ЗЕРКАЛЬНЫЙ (`unit.script:7842`): цель обязана
        // быть НЕ врагом и раненой, иначе приказ не исполняется. Союзник
        // другого игрока приказом лечится (в отличие от автопоиска, где
        // ячейка сверяется с `myplmask`).
        .filter(|(owner, _)| {
            if priest {
                heal_target_ok(w, my_owner, target)
            } else {
                w.is_enemy(my_owner, *owner)
            }
        })
        // `_unit_CanKill` — материал цели обязан входить в `kmask`
        // (unit.script:193-198): без ствола под цель `_unit_TryAttack` вернёт
        // `targetnotvalid` и снимет приказ (`weapon = -1`, `:8168-8175`).
        // У священника `kmask = body` (unit.script:1156), поэтому «лечи вот
        // это здание» приказом не исполняется.
        .filter(|_| {
            let c = &w.classes[w.units[i].class as usize];
            c.can_kill(w.target_material(target))
        });
    let Some((_, tpos)) = valid else {
        // Невалидный attackobj: снять только этот приказ и выйти из
        // action_attack (miscext.script:306–315; unit.script:8361–8376).
        crate::movement::cancel_chase(w, i);
        return;
    };
    if w.units[i].chase == Some(target) && attack_clip_blocks_move(w, i) {
        return;
    }
    let Some((slot, wp)) = weapon_for_target(w, i, target, tpos) else {
        crate::movement::cancel_chase(w, i);
        return;
    };
    let delta = tpos - my_pos;
    let far = out_of_max_range(delta, effective_range(w, i, target, tpos, &wp));
    let close = delta.len_sq() < wp.range_min * wp.range_min;
    let stand = holds_position(&w.units[i]);
    let mut detect = w.classes[w.units[i].class as usize].search_radius();
    if w.classes[w.units[i].class as usize].min_attack_radius() < melee_radius()
        && matches!(crate::orders::slot(&w.units[i], 1), Order::Guard { .. })
    {
        detect = detect.min(guard_chase_radius());
    }
    if (stand && (far || close))
        || (far
            && !pursue(
                w,
                i,
                topo,
                target,
                tpos,
                wp.range_max,
                (!lock).then_some(detect),
            ))
    {
        crate::movement::cancel_chase(w, i);
        return;
    }
    w.units[i].weapon_slot = slot;
    w.units[i].chase = Some(target);
    w.units[i].weapon_ready = true;
    if !priest {
        prepare_chase(w, i, target, tpos, close, stand);
    }
}

/// Подготовка обстрела точки — всё, что `_unit_TryAttackPoint`
/// (`unit.script:7514-7765`) решает ДО выстрела: выбор ствола по точке и два
/// условия, снимающие приказ. Сам выстрел — [`attack_point`], подход —
/// [`crate::movement`].
///
/// ```text
/// weapon := _unit_GetWeaponToAttackIndexByPoint(goHnd, tx, tz)     // :7528
///    внутри: bonusrng := (py − dstHeight)*2, БЕЗ MaxFloat           // :6339
/// if weapon = -1 then res := 2; _unit_RemoveOrder(goHnd, curOrder) // :7740-7746
/// bonusrng := MaxFloat((py − dstHeight)*2, 0)   // :7552 — уже С клипом
/// bDistanceFar := dist > radiusmax + rbonus                        // :7568
/// bDistanceOk  := (not bDistanceFar) and (dist >= radiusmin)       // :7569
/// bStandGround := bstandground and (standtime > 0)                 // :7570
/// if (not bDistanceOk) and bStandGround then
///    res := 2; _unit_RemoveOrder(goHnd, curOrder)                  // :7605-7613
/// ```
///
/// Приказ, выданный игроком, hold СНИМАЕТ (player.script:2458), поэтому
/// последняя ветка достижима только когда «держать позицию» включили ПОСЛЕ
/// приказа.
///
/// Сужение `radiusmax −= gc_obj_maxattackradiusdisp·uniqrnd` у только что
/// тронувшегося орудия (`:7564-7565`) живёт в [`point_range`] — оно обязано
/// быть общим у «стреляю», «еду» и «снимаю приказ», иначе орудие затопчется
/// на границе. Счётчик — [`crate::world::Unit::stand_ticks`].
///
/// Слишком близкая точка (`dist < radiusmin`) — ОТХОД [`run_away`]
/// (`_unit_DoRunAway`, `:7603`), а не молчаливое стояние: это единственное
/// место ядра, где отход выдаёт себе сам юнит.
fn attack_point_order(w: &mut World, i: usize, point: V2) {
    let dist = (point - w.units[i].pos).len();
    // ДВЕ РАЗНЫЕ величины одного перепада высот, и это не описка оригинала:
    // выбор ствола считает свой бонус БЕЗ клипа ([`point_select_bonus`],
    // `:6339`), а дистанционные гейты ниже — С клипом (`:7552`).
    // Высота точки — `RayCastWater` ([`Map::surface_height_at`], `:7550-7551`
    // и та же пара строк в выборе ствола `:6336-6337`): над водой в дело идёт
    // ГЛАДЬ, а не дно озера.
    let (h_shooter, h_point) = (
        w.map.height_at(w.units[i].pos),
        w.map.surface_height_at(point),
    );
    let slot = {
        let slots = crate::upgrade::slots_of(w, w.units[i].owner, w.units[i].class);
        crate::class::select_weapon_by_point(&slots, dist, point_select_bonus(h_shooter, h_point))
    };
    // Ствола под эту дистанцию нет — приказ снимается (`weapon = -1`, `:7740`).
    let Some(slot) = slot else {
        crate::orders::finish(&mut w.units[i]);
        return;
    };
    w.units[i].weapon_slot = slot as u8;
    w.units[i].weapon_ready = true;
    let Some(wp) = crate::upgrade::weapon_of(w, w.units[i].owner, w.units[i].class, slot as u8)
    else {
        crate::orders::finish(&mut w.units[i]);
        return;
    };
    let rmax = point_range(w, i, point, wp.range_max);
    // `bDistanceFar` — общий предикат ядра ([`out_of_max_range`], кирпич
    // N-K89): «дошёл», «стреляю» и «снимаю приказ по hold» обязаны отвечать
    // одинаково.
    let far = out_of_max_range(point - w.units[i].pos, rmax);
    let distance_ok = !far && dist >= wp.range_min;
    if distance_ok {
        return;
    }
    // `bStandGround := bstandground and (standtime > 0)` (`:7570`): держащий
    // позицию юнит приказ СНИМАЕТ (`:7605-7613`). Вторая половина гейта
    // существенна — юнит, тронувшийся в этом же тике, приказ ещё исполняет.
    if w.units[i].stand_ground && w.units[i].stand_ticks > 0 {
        crate::orders::finish(&mut w.units[i]);
        return;
    }
    // Далеко — едем к САМОЙ точке (`_unit_SetSTP`, `:7544`; шаг делает
    // [`crate::movement`]). Ближе `radiusmin` — отходим (`:7603`).
    if !far {
        run_away(w, i, point);
    }
}

/// `_unit_DoRunAway(goHnd, tx, tz)` (`unit.script:7184-7239`) для обстрела
/// местности:
///
/// ```text
/// minsearchdist := objprop.minattackradius                        // :7189
/// if minsearchdist > gc_unit_runawaydist then deltadst := 3.5     // :7191-7192
/// else deltadst := Clamp(minsearchdist - dist, 0.75, 3.5)         // :7194-7196
/// dst := позиция + normalize(позиция → точка)·(−deltadst)         // :7199
/// dst клипуется в границы карты                                   // :7224-7236
/// _unit_OrderMove(dst, mode = runaway, bDoFirst = True)           // :7237
/// ```
///
/// Приказ движения встаёт ПЕРЕД обстрелом (`bDoFirst`), поэтому отход
/// исполняется целиком, а обстрел возвращается сам, когда юнит дошёл.
/// Режима `runaway` у нашего [`Order::Move`] нет (`gc_obj_order_move_mode_*` —
/// долг записи `sim.orders`), поэтому и `_unit_IsRunAway` (`:7201`) повторного
/// отхода не отменяет: у нас его и не может быть — пока в слоте 0 стои́т Move,
/// [`attack_point_order`] не вызывается вовсе.
fn run_away(w: &mut World, i: usize, point: V2) {
    let pos = w.units[i].pos;
    let dist = (point - pos).len();
    let minsearch = w.classes[w.units[i].class as usize].min_attack_radius();
    let delta = if minsearch > runaway_dist() {
        runaway_dist()
    } else {
        (minsearch - dist).clamp(runaway_min(), runaway_dist())
    };
    let dir = point - pos;
    let away = if dir == V2::ZERO {
        // Точка РОВНО под орудием — случай достижимый: у гаубицы
        // `radiusmin = 700 px` (unit.script:1739), и клик прямо по стволу даёт
        // `dist = 0 < radiusmin`, то есть отход. Оригинал в этой ветке тратит
        // ДВА броска `RandomExt` и уходит в случайную сторону
        // (`_misc_GetPositionOnLine`, misc.script:1717-1720); мы берём текущее
        // направление корпуса.
        //
        // РАСХОЖДЕНИЕ ОСОЗНАННОЕ (`docs/design/nr1a-attackpoint.md` §3): лишние
        // броски сдвинули бы поток [`crate::rng::Rng`] всей партии, а
        // вырожденная ветка от этого становится лишь ДЕТЕРМИНИРОВАННОЙ — юнит
        // всё так же отходит на ту же дистанцию, только предсказуемо.
        w.units[i].facing
    } else {
        dir.norm()
    };
    // unit.script:7224–7236: выход за границу отступает внутрь на 0.25.
    let dst = pos - away.scale(delta);
    let inset = Fx::ONE / 4;
    let bound = |x, size| {
        let max = Fx::from_num(size);
        if x < Fx::ZERO {
            inset
        } else if x >= max {
            max - inset
        } else {
            x
        }
    };
    let dst = V2::new(bound(dst.x, w.map.width()), bound(dst.y, w.map.height()));
    // Для runaway конечный доворот пропускается (onendpointreached.inc:19–30).
    let dir_front = w.units[i].facing;
    let order = Order::Move {
        goal: dst,
        field: dst,
        loose_slot: false,
        attack: false,
        arrived: false,
        dir: dir_front,
        landing: false,
        runaway: true,
    };
    crate::orders::add(&mut w.units[i], order, false, true);
}

/// `gc_unit_runawaydist = 3.5` (`dmscript.global:199`) — предел одного отхода.
fn runaway_dist() -> Fx {
    Fx::from_num(7) / 2
}

/// `gc_objectEpsilonDist*3 = 0.75` (`dmscript.global:817`) — минимальный отход.
fn runaway_min() -> Fx {
    Fx::from_num(3) / 4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_displacement_must_exceed_the_distance_dependent_limit() {
        // unit.script:8051–8067. В точке излома действует нижняя ветка.
        for (distance, limit) in [
            (3, Fx::ONE / 2),
            (5, Fx::from_num(5) / 7),
            (10, Fx::from_num(10) / 4),
            (15, Fx::from_num(3)),
            (25, Fx::from_num(4)),
        ] {
            let distance = Fx::from_num(distance);
            assert!(!refresh_stp(distance, limit * limit));
            assert!(refresh_stp(distance, limit * limit + Fx::DELTA));
        }
    }
}
