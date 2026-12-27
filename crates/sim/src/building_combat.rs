//! Здания в бою: башня стреляет, здание догорает, стена утаскивает соседей,
//! ворота переключают проход (`sim.building-combat`, `sim.walls`).
//!
//! Спеки — `docs/spec/building-combat.md`, `docs/spec/walls.md`;
//! разбор решений — `docs/design/ya2-damage.md`.
//!
//! Место в тике: сразу за [`crate::projectile::run`]. В оригинале здание —
//! отдельная стейт-машина с интервалом 33 мс (`ref/refbuilding.prop:171`), у
//! нас она приведена к тику 50 мс; следствие — скорость догорания, см.
//! [`slow_death`].

use crate::building::BuildingId;
use crate::class::mmask;
use crate::fx::{Fx, V2};
use crate::world::{Target, UnitId, World};

mod blockhouse;
mod shotpoints;
pub(crate) mod tower;
pub use blockhouse::BlockhouseShot;
pub use tower::TowerShot;

/// `gc_BuildingSlowDeathHP` (dmscript.global:129) — порог, ниже которого
/// здание догорает само.
pub const SLOW_DEATH_HP: i32 = 1999;
/// `gc_BuildingSlowDeathSpeed` (dmscript.global:131).
pub const SLOW_DEATH_SPEED: i32 = 90;
/// Радиус цепной смерти стены, тайлы (`_misc_DoWallDamage`,
/// miscext2.script:236).
pub fn wall_chain_radius() -> Fx {
    Fx::from_num(3) / 2
}

/// Фаза зданий: перезарядка → автопоиск цели → выстрел → догорание → смерти.
///
/// Порядок взят из `units/building.inc/nothing.inc`: тик `attackdelay`
/// (:330-331), автопоиск (:426-436), медленная смерть (:456-470), затем
/// `DoProgressOrders` → `_unit_BuildingTryAttack` (doprogressorders.inc:384).
/// Единственная перестановка — выстрел поднят перед догоранием: у оригинала
/// это разные ветки одного тика, наблюдаемой разницы нет (догорающее здание
/// стреляет ровно до того тика, в котором умрёт).
pub(crate) fn run(w: &mut World) {
    // Мирное время: башня ищет цель по тому же территориальному правилу, что и
    // юнит ([`crate::combat::acquire`]) — гейт стои́т внутри [`acquire`]. Башня,
    // стоящая на своей земле, видит зашедшего врага и убивает его с одного
    // попадания (правило урона, `combat::do_damage`); башня на чужой земле
    // слепа. Догорание — не агрессия, тикает всегда.
    // Скан-сетка для гейта «свои под ядром» — ЛЕНИВО, как в
    // [`crate::combat::attack`]: миров без стреляющих ядром башен она не
    // касается вовсе.
    let mut sg = std::mem::take(&mut w.scratch.scan_grid);
    let mut sg_ready = false;
    // Маска врагов по владельцу — то же `gPlayer[pl].enemyplmask`, что у
    // [`crate::combat::acquire`]: гейт ячейки решётки спрашивает её ДО того,
    // как раскрыть содержимое (`_misc_ScanGridCellDataCheckNeeded`,
    // misc.script:6606-6625).
    let mut enemy_mask = [0u16; crate::world::MAX_PLAYERS];
    for (o, m) in enemy_mask.iter_mut().enumerate() {
        for e in 0..crate::world::MAX_PLAYERS {
            if w.is_enemy(o as u8, e as u8) {
                *m |= 1u16 << e;
            }
        }
    }
    for i in 0..w.buildings.len() {
        if !w.buildings[i].alive {
            continue;
        }
        w.buildings[i].cooldown = w.buildings[i].cooldown.saturating_sub(1);
        if w.buildings[i].search_enemy {
            acquire(w, i, &enemy_mask, &mut sg, &mut sg_ready);
            try_attack(w, i, &mut sg, &mut sg_ready);
        } else {
            // N-K112: без bsearchenemy закрыт поиск (building.inc/nothing.inc:426),
            // а у обоих приказов _unit_BuildingTryAttack сохраняет res = 2
            // (unit.script:8458,8468) и снимает цель и приказ (:8574–8580).
            drop_attack_order(w, i);
        }
        slow_death(w, i);
    }
    w.scratch.scan_grid = sg;
    crate::combat::apply_deaths(w);
}

/// `_unit_DoSearchVictim` для здания (`bld/nothing.inc:426-436`): ищет, только
/// если `searchradius > 0`, `bsearchenemy` (проверен в [`run`]) и приказа нет.
///
/// Найденная цель принимается, только если `_unit_CanKill` (unit.script:7332):
/// башня бьёт по телам, дереву, деревянной и каменной стене и зданиям
/// (unit.script:2233), блокгауз — только по телам (unit.script:2548).
///
/// **Ближняя граница окна поиска — `detectradiusmin`, а не `radiusmin`.**
/// `_unit_GetWeaponToAttackIndex` рассматривает слот только при
/// `dist >= detectradiusmin` (unit.script:6354); слот с негодной дистанцией
/// не выбирается вовсе, и цель в «мёртвой зоне» ЦЕЛЬЮ НЕ СТАНОВИТСЯ. Без
/// этого один юнит, подошедший к башне вплотную, выбирался бы как ближайший
/// и глушил её навсегда: `try_attack` ронял бы приказ по `radiusmin`, а
/// следующий тик выбирал бы того же глушителя снова.
///
/// Здания как цели башни здесь НЕ ищутся: у нас в них нет ни очереди, ни
/// приоритета оригинала, а `_unit_SearchEnemyScanCellsLongRange` со
/// `scanmode = 0` берёт первое подходящее из клетки. Долг — `ya2-damage.md` §7.
fn acquire(
    w: &mut World,
    i: usize,
    enemy_mask: &[u16; crate::world::MAX_PLAYERS],
    sg: &mut crate::grid::ScanGrid,
    sg_ready: &mut bool,
) {
    // Приказ обстрела точки закрывает автопоиск целиком: `_unit_DoSearchVictim`
    // зовётся только при `orders[0].itype = gc_obj_order_type_none`
    // (`bld/nothing.inc:429`) — то есть у здания БЕЗ приказа (кирпич N-K84).
    if w.buildings[i].attack_point.is_some() {
        return;
    }
    let class = w.buildings[i].class as usize;
    let bc = &w.building_classes[class];
    let Some(wp) = &bc.weapon else { return };
    let (search, kmask, detect_min) = (bc.search_radius, bc.kmask, wp.detect_min);
    if search <= Fx::ZERO || kmask == 0 {
        return;
    }
    let my_pos = w.buildings[i].pos();
    let my_owner = w.buildings[i].owner;
    // Мирное время: гейт СВОЕЙ ячейки — тот же `_misc_IsCorrectScanCellOwner`,
    // что у юнита (unit.script:5148; у башни — `_unit_SearchEnemyScanCells
    // LongRange`; гейт СВОЕЙ ячейки приходит выше — из _unit_DoSearchVictim :7250 и nothing.inc:181-182). На чужой земле башня не видит никого.
    let peace = w.peace_mode();
    if peace && !w.peace_cell_ok(my_owner, my_pos) {
        return;
    }

    // Валидация существующей цели: жива, враг, в кольце [detectradiusmin,
    // searchradius]. Цель, вошедшая в мёртвую зону, сбрасывается — иначе она
    // так же намертво заняла бы слот.
    if let Some(t) = w.buildings[i].chase {
        let keep = w.target_playable(t)
            && kmask & mmask(w.target_material(t)) != 0
            && w.target_owner(t)
                .zip(w.target_pos(t))
                .is_some_and(|(owner, pos)| {
                    let d2 = (pos - my_pos).len_sq();
                    w.is_enemy(my_owner, owner)
                        && d2 <= search * search
                        && d2 >= detect_min * detect_min
                });
        if keep {
            return;
        }
        w.buildings[i].chase = None;
    }

    // Кандидаты — из СКАН-СЕТКИ, а не полным перебором юнитов (кирпич N-P9).
    // У оригинала башня ходит через `gScanGrid` тем же
    // `_unit_SearchEnemyScanCellsLongRange`, что и юнит: окно ячеек
    // (`_misc_CalcScanCellsMinMax`, misc.script:2446-2466), маска владельцев
    // ячейки (`:6606-6625`), и только потом содержимое. У нас же каждое
    // вооружённое здание перебирало ВСЕ юниты карты каждый тик.
    //
    // Ответ побитово тот же: выбирается строгий минимум по (dist², индекс) —
    // от порядка обхода он не зависит, а окно ячеек накрывает весь круг
    // радиуса `search` ([`crate::grid::ScanGrid::ring_radius`]). Решётка
    // держит ровно `is_playable`-юнитов — тот же фильтр, что стоял здесь.
    //
    // Собирается решётка ЛЕНИВО и не чаще раза за фазу: позиции внутри фазы не
    // меняются (смерти применяются в конце, `apply_deaths`), поэтому одна
    // сборка обслуживает и поиск цели, и гейт «свои под ядром» в
    // [`try_attack`].
    if !*sg_ready {
        sg.rebuild(&w.map, &w.units, &w.buildings);
        *sg_ready = true;
    }
    let mine = enemy_mask
        .get(my_owner as usize)
        .copied()
        .unwrap_or(u16::MAX);
    let (bcx, bcy) = crate::grid::ScanGrid::cell_of(my_pos);
    let r1 = crate::grid::ScanGrid::ring_radius(search);
    let (cx0, cy0, cx1, cy1) = sg.window(bcx, bcy, r1);
    let search_sq = search * search;
    let detect_min_sq = detect_min * detect_min;
    let bc = &w.building_classes[class];
    let direct = bc
        .weapon
        .as_ref()
        .is_some_and(|wp| crate::terrain_fire::immediate(w, wp));
    let visible = |pos| {
        if wp.weapon_type == crate::weapon::W_PPOINTTTOW {
            tower::can_acquire(&bc.sid, pos - my_pos)
        } else {
            !direct || blockhouse::can_acquire(w, &bc.sid, my_pos, pos)
        }
    };
    let mut best: Option<(Fx, u32)> = None;
    for cy in cy0..=cy1 {
        for cx in cx0..=cx1 {
            if sg.mask(cx, cy) & mine == 0 {
                continue;
            }
            for &entry in sg.cell(cx, cy) {
                let Some(j) = crate::grid::ScanGrid::unit_of(entry) else {
                    continue;
                };
                let u = &w.units[j];
                if !w.is_enemy(my_owner, u.owner) {
                    continue;
                }
                if kmask & mmask(w.classes[u.class as usize].material) == 0 {
                    continue;
                }
                let d2 = (u.pos - my_pos).len_sq();
                if d2 > search_sq || d2 < detect_min_sq {
                    continue;
                }
                // Гейт ячейки кандидата (unit.script:4997): своя и ничейная
                // земля.
                if peace && !w.peace_cell_ok(my_owner, u.pos) {
                    continue;
                }
                if best.is_none_or(|prev| (d2, j as u32) < prev) && visible(u.pos) {
                    best = Some((d2, j as u32));
                }
            }
        }
    }
    #[cfg(debug_assertions)]
    {
        assert_eq!(
            best,
            acquire_by_full_scan(
                w,
                my_owner,
                my_pos,
                kmask,
                detect_min..=search,
                peace,
                visible
            ),
            "выбор цели по решётке обязан совпасть с полным перебором юнитов"
        );
    }
    if let Some((_, j)) = best {
        w.buildings[i].chase = Some(Target::Unit(UnitId {
            index: j,
            generation: w.units[j as usize].generation,
        }));
    }
}

/// Прежний полный перебор юнитов — оставлен ЖИВЫМ сторожем: в отладочной
/// сборке [`acquire`] сверяет с ним свой ответ на каждом заходе, поэтому
/// расхождение решётки и перебора (юнит вне карты, промах окна ячеек) ловится
/// всем набором тестов, а не голденом одного сценария.
#[cfg(debug_assertions)]
fn acquire_by_full_scan(
    w: &World,
    my_owner: u8,
    my_pos: V2,
    kmask: u32,
    range: std::ops::RangeInclusive<Fx>,
    peace: bool,
    visible: impl Fn(V2) -> bool,
) -> Option<(Fx, u32)> {
    let mut best: Option<(Fx, u32)> = None;
    for j in 0..w.units.len() {
        let u = &w.units[j];
        if !u.is_playable() || !w.is_enemy(my_owner, u.owner) {
            continue;
        }
        if kmask & mmask(w.classes[u.class as usize].material) == 0 {
            continue;
        }
        let d2 = (u.pos - my_pos).len_sq();
        if d2 > *range.end() * *range.end() || d2 < *range.start() * *range.start() {
            continue;
        }
        if peace && !w.peace_cell_ok(my_owner, u.pos) {
            continue;
        }
        if best.is_none_or(|prev| (d2, j as u32) < prev) && visible(u.pos) {
            best = Some((d2, j as u32));
        }
    }
    best
}

/// `_unit_BuildingTryAttack` (unit.script:8456-8582), урезанный до того, что
/// у нас есть. Одна функция на ДВЕ ветки оригинала: `attackobj` —
/// автоприцел башни (`bld/doprogressorders.inc:384-392`, `bpoint = False`) — и
/// `attackpoint` — приказ игрока бить по земле (`:398-403`, `bpoint = True`,
/// кирпич N-K84).
///
/// Перенесено: бонус дальности от высоты **с множителем 3** (unit.script:8497
/// — у зданий 3, тогда как у юнитов 4/2, unit.script:7856-7860) и только для
/// оружия дальше `gc_unit_meleeattackradius` (:8502-8505); окно
/// `[radiusmin, radiusmax + rbonus]` (:8506-8508); провал дистанции снимает
/// приказ совсем (:8510-8514); гейт `attackdelay = 0` (:8519); выбор ствола ПО
/// ТОЧКЕ со своим бонусом `*2` (`_unit_GetWeaponToAttackIndexByPoint`,
/// unit.script:8474, тело :6327-6371); препятствие на линии огня
/// (`_misc_IsBuildingInRay`, :8531 — гейт по `bcheckfriendonline` ствола,
/// :8528).
///
/// Расход на выстрел перенесён (Долги-Ядро-2): `_unit_EnoughResForShot` +
/// `_unit_ApplyWeaponCost` (unit.script:8524, :8559) — башне eur это железо 10 +
/// уголь 30 (unit.script:2229-2230). ЗОЛОТОГО гейта у зданий нет
/// (building-combat.md §6.2: `res[gold] < 4` живёт в `_unit_TryAttack`, которым
/// здания не пользуются), поэтому платится только `weapon.cost`.
///
/// **`bEnoughRes` считается ДО луча, и это не косметика** (:8524-8531): не
/// хватило железа — ветка выстрела пропускается целиком, `res` остаётся 0 и
/// приказ НЕ снимается; хватило, но луч перекрыт — приказ снимается, а
/// ресурсы не тратятся. Поэтому здесь сперва `can_pay_price`, и только после
/// луча — `try_pay_price`.
///
/// «Свои под ядром» (`_unit_CheckFriendlyFireExplosion`, :8533) перенесены
/// кирпичом N-R1-f — [`crate::friendlyfire::building_shot_allowed`]: башня не
/// кладёт ядро в кучу, где своих больше четверти. Отказ стои́т ДО списания
/// стоимости выстрела, как в оригинале (`_unit_ApplyWeaponCost` зовётся
/// только в `else`-ветке, `:8559`). Бросок ГПСЧ оригинала (`:5301`) не
/// воспроизводится — гейт обязан быть чистой функцией от `World`
/// (`nr1f-friendly-fire.md` §5 п. 3).
///
/// Сектор обстрела ShotPoints — на теге атаки
/// (bld/ontagstates.inc:388,430), после оплаты.
fn try_attack(w: &mut World, i: usize, sg: &mut crate::grid::ScanGrid, sg_ready: &mut bool) {
    // Что исполняем. Приказ обстрела точки старше автоприцела: пока он стоит,
    // `acquire` цель не ищет (`bld/nothing.inc:429`), а сам приказ гасит STO
    // (`bNewSTO` при `trgHnd = 0`, unit.script:8485-8487) — у нас это делает
    // `World::order_attack_point_buildings`.
    let (target, aim) = match w.buildings[i].attack_point {
        Some(point) => (None, point),
        None => {
            let Some(t) = w.buildings[i].chase else {
                return;
            };
            let Some(p) = w.target_pos(t) else {
                return;
            };
            (Some(t), p)
        }
    };
    let class = w.buildings[i].class as usize;
    let owner = w.buildings[i].owner;
    // Ствол — из `objbase` владельца: `attrangeperc` бьёт по башне
    // (`<csid>aca.16/.17` перечисляют `eurtow`, country.script:3541, 3547).
    //
    // «Ствола нет вовсе» — это тот же `weapon = -1` оригинала
    // (`_unit_GetWeaponToAttackIndex`/`…ByPoint`, unit.script:8471, :8474):
    // ветка `if (weapon>-1)` не берётся, `res` остаётся 2 (:8570-8571) и хвост
    // снимает приказ (:8574-8577). С поставочными данными недостижимо (приказ
    // берут только `bartprepare`-здания, а у них ствол есть; цель ставит
    // `acquire`, который без ствола не работает), но ветка обязана вести себя
    // как оригинал, а не молча ждать.
    let Some(wp) = crate::upgrade::building_weapon_of(w, owner, class as u16) else {
        drop_attack_order(w, i);
        return;
    };
    let my_pos = w.buildings[i].pos();
    let dist = (aim - my_pos).len();
    // Выбор по объекту и точке проверяет окно детекта с подписанным
    // бонусом (py − ty)*2, unit.script:6327–6357,6376–6417,8471–8474.
    let height_delta = w.map.surface_height_at(my_pos) - w.map.surface_height_at(aim);
    let slots = std::slice::from_ref(&wp);
    let selected = if let Some(t) = target {
        crate::class::select_weapon(
            slots,
            mmask(w.target_material(t)),
            w.building_classes[class].kmask,
            dist,
            height_delta * 2,
            true,
        )
    } else {
        crate::class::select_weapon_by_point(slots, dist, height_delta * 2)
    };
    if selected.is_none() {
        drop_attack_order(w, i);
        return;
    }
    // bonusrng := (py-ty)*3 (unit.script:8497). Знак НЕ проверяется: цель выше
    // башни даёт ОТРИЦАТЕЛЬНЫЙ бонус — буквальность оригинала.
    let rbonus = if wp.range_max > crate::combat::melee_radius() {
        height_delta * 3
    } else {
        Fx::ZERO
    };
    // Окно дистанции здания — СВОЙ предикат, а не `combat::out_of_max_range`
    // (кирпич N-K89): у оригинала это другая функция,
    // `_unit_BuildingTryAttack` (unit.script:8456), со своим `dst` (:8499),
    // своим `bDistanceFar` (:8507) и прибавкой `bonusrng := (py-ty)*3`
    // (:8497), которой у `_unit_TryAttack` нет; проверка двусторонняя и
    // снимает приказ целиком (:8506-8514).
    if dist < wp.range_min || dist > wp.range_max + rbonus {
        // `_unit_ClearOrders` — цель сбрасывается совсем (unit.script:8514).
        drop_attack_order(w, i);
        return;
    }
    // Гейт паузы ствола стои́т РОВНО здесь — после выбора ствола (:8474) и
    // окна дистанции (:8506-8514), внутри `else`-ветки `bDistanceOk`
    // (:8516-8519). Порядок наблюдаем: приказ на точку вне окна оригинал
    // снимает ближайшим тактом даже при `attackdelay > 0`, и только годная
    // точка ждёт конца паузы (у башни 400 кадров = 250 тиков,
    // unit.script:2227). Второе слагаемое гейта — `(actiontag and attack) = 0`
    // (:8521), тег уже проигрываемой анимации выстрела; анимаций в ядре нет,
    // поэтому у нас гейт один — `cooldown`.
    if w.buildings[i].cooldown != 0 {
        return;
    }
    // Расход железа и угля на выстрел (`_unit_EnoughResForShot`, :8524). Не
    // хватило — НЕ стреляем, кулдаун НЕ ставим, цель держим: у оригинала при
    // `bEnoughRes = False` ветка выстрела пропускается целиком
    // (`if bEnoughRes then …`, :8525-8564), `res` остаётся 0, приказ не
    // снимается — следующий тик пробует снова. Штрафной паузы «нет
    // боеприпасов» (как у юнита `NO_AMMO_TICKS`) у зданий нет.
    let pays = wp.shot_cost != [0; crate::class::NUM_RESOURCES];
    if pays && !w.can_pay_price(owner, &wp.shot_cost) {
        return;
    }
    // Препятствие на линии огня (`_misc_IsBuildingInRay`, :8531): СВОЁ (не
    // вражеское) не стеновое здание между башней и точкой прицела запрещает
    // выстрел, ставит паузу в секунду и СНИМАЕТ приказ (:8535-8536 и общий
    // хвост `res = 2`, :8574-8580). Гейт — `bcheckfriendonline` ствола
    // (:8528); у башенного `PPOINTTTOW` он True (weapon.script:56, в списке
    // отключений :483-492 его нет).
    let checks_ray = w
        .weapons
        .get(wp.weapon_type as usize)
        .is_some_and(|t| t.check_friend_on_line);
    if checks_ray
        && crate::ray::obstacle_in_ray(w, owner, Some(i as u32), None, my_pos, aim).is_some()
    {
        // `attackdelay := MaxFloat(attackdelay, 1)` — секунда игрового времени
        // (:8536; соседняя :8537 — `attackmaxdelay`, шкала индикатора), у нас
        // 20 тиков.
        w.buildings[i].cooldown = w.buildings[i].cooldown.max(OBSTACLE_TICKS);
        drop_attack_order(w, i);
        return;
    }
    // «Свои под ядром» (`:8533`) — вторым гейтом, сразу за лучом. Приказ
    // обстрела ТОЧКИ его не проходит вовсе: у оригинала условие начинается с
    // `orders[0].itype <> gc_order_type_attackpoint`, то есть по ручной точке
    // башня кладёт ядро куда велено, даже поверх своих.
    if target.is_some() && crate::friendlyfire::needs_bodies(&wp, false) {
        if !*sg_ready {
            sg.rebuild(&w.map, &w.units, &w.buildings);
            *sg_ready = true;
        }
        if !crate::friendlyfire::building_shot_allowed(w, sg, i, &wp, aim) {
            // Отказ: `res := 2` — внизу функции это `SetSTO(0)` +
            // `RemoveOrder(0)` (`:8574-8577`), то есть цель брошена и на
            // следующем скане ищется заново, плюс пауза 1 с (`:8536`).
            w.buildings[i].cooldown = w.buildings[i].cooldown.max(OBSTACLE_TICKS);
            drop_attack_order(w, i);
            return;
        }
    }
    let id = BuildingId {
        index: i as u32,
        generation: w.buildings[i].generation,
    };
    let shot = if crate::terrain_fire::immediate(w, &wp) {
        blockhouse::prepare(w, id, aim, target.is_none())
    } else {
        blockhouse::Shot::Ordinary
    };
    if matches!(shot, blockhouse::Shot::Blocked) {
        w.buildings[i].cooldown = OBSTACLE_TICKS;
        drop_attack_order(w, i);
        return;
    }
    if pays && !w.try_pay_price(owner, wp.shot_cost) {
        return;
    }
    let me = Target::Building(id);
    if matches!(shot, blockhouse::Shot::OutsideSector) {
        // ontagstates.inc:401–414. Цена уже списана, пауза остаётся нулевой.
        drop_attack_order(w, i);
        return;
    }
    if wp.weapon_type == crate::weapon::W_PPOINTTTOW {
        let (end, end_y) = shot_end(w, target, aim);
        let Some(volley) = tower::Volley::prepare(w, id, end, end_y) else {
            // ontagstates.inc:401–414,437–449. Нулевой attackdelay уже проверен.
            drop_attack_order(w, i);
            return;
        };
        crate::projectile::fire_tower(w, &wp, volley, end);
    } else {
        match target {
            // Выстрел по цели (`bld/ontagstates.inc:398`).
            Some(t) => crate::combat::shoot(w, me, owner, &wp, my_pos, (aim, None), t),
            // Выстрел по ТОЧКЕ: снаряд без цели, `_unit_DoProjectile(myHnd, 0,
            // False, …)` (`bld/ontagstates.inc:434`). Мгновенного урона в этой
            // ветке у оригинала нет вовсе — в отличие от ветки по цели (:393-397).
            None if !matches!(shot, blockhouse::Shot::Ports(_)) => {
                crate::combat::shoot_point(w, me, owner, &wp, my_pos, aim)
            }
            None => {}
        }
        if let blockhouse::Shot::Ports(mask) = shot {
            blockhouse::emit(w, id, aim, target.is_none(), wp.dispersion, mask);
        }
    }
    // `attpause := attpause*individual.attackrate` (unit.script:10760-10761):
    // индивидуальный `single_attpauseperc` башни — множитель ПАУЗЫ этого
    // объекта, поверх поклассового `objbase.weapon[i].pause`.
    let rate = w.buildings[i].attack_rate;
    w.buildings[i].cooldown = if rate == crate::fx::Fx::ONE {
        wp.pause_ticks
    } else {
        (crate::fx::Fx::from_num(wp.pause_ticks) * rate)
            .round()
            .to_num::<i64>()
            .clamp(0, i64::from(u16::MAX)) as u16
    };
}

/// weapon.script:672–736, ontagstates.inc:386,424–427. На теге атаки
/// смещаем прицел к центру коробки здания или корабля. Дистанция и луч
/// до оплаты, как и поиск, проверяются по позиции объекта.
pub(crate) fn shot_end(w: &mut World, target: Option<Target>, aim: V2) -> (V2, Fx) {
    let height = w.map.surface_height_at(aim);
    let (center, axis, y, min, span) = match target {
        Some(Target::Building(id)) => {
            let b = &w.buildings[id.index as usize];
            let class = &w.building_classes[b.class as usize];
            let (min, span) = if class.is_wall() {
                (Fx::lit("0.15"), Fx::lit("0.3"))
            } else {
                (Fx::lit("0.2"), Fx::lit("0.4"))
            };
            (
                class.aabb_center,
                b.direction(class),
                class.aabb_y,
                min,
                span,
            )
        }
        Some(Target::Unit(id)) => {
            return crate::naval::ship_shot_end(w, id).unwrap_or((aim, height));
        }
        None => return (aim, height),
    };
    let offset = axis.scale(center.x) + V2::new(-axis.y, axis.x).scale(center.y);
    let dy = (y[0] + y[1]) * (min + crate::projectile::random_unit(w) * span);
    (aim + offset, height + dy)
}

/// `res := 2` (unit.script:8574-8580): `_unit_SetSTO(goHnd, 0)` и
/// `_unit_RemoveOrder(goHnd, 0)` — здание теряет и цель, и приказ обстрела.
fn drop_attack_order(w: &mut World, i: usize) {
    w.buildings[i].chase = None;
    w.buildings[i].attack_point = None;
}

/// `MaxFloat(attackdelay, 1)` — секунда игрового времени (unit.script:8536).
const OBSTACLE_TICKS: u16 = crate::TICK_RATE as u16;

/// Медленная смерть (`bld/nothing.inc:456-470`):
///
/// ```text
/// if bslowdeath and (hp <= gc_BuildingSlowDeathHP) then
///    hp := hp - (floor(deltatime*gc_BuildingSlowDeathSpeed)+1)
///    if hp < 10 then essential_death
/// ```
///
/// `deltatime` у оригинала — интервал стейт-машины здания, 33 мс
/// (`ref/refbuilding.prop:171`): `floor(0.033·90)+1 = 3` hp за тик ≈ 91 hp/с.
/// У нас тик 50 мс, и мы считаем по СВОЕМУ `deltatime`:
/// `floor(0.05·90)+1 = 5` hp за тик = 100 hp/с. Разница — 10 %, и она
/// осознанная: держать у зданий отдельный таймер 33 мс значит завести второй
/// такт в детерминированном ядре. Разбор — `ya2-damage.md` §5.
///
/// Порог смерти — `hp < 10`, а не `hp <= 0`: догорающее здание умирает, не
/// доходя до нуля.
fn slow_death(w: &mut World, i: usize) {
    let class = w.buildings[i].class as usize;
    if !w.building_classes[class].bslowdeath {
        return;
    }
    let b = &mut w.buildings[i];
    if !b.built || b.hp > SLOW_DEATH_HP {
        return;
    }
    b.hp -= SLOW_DEATH_SPEED / crate::TICK_RATE as i32 + 1;
    if b.hp < 10 {
        b.hp = 0;
    }
    // Догорание — единственный путь к hp <= 0 мимо урона, поэтому пометка
    // кандидата на смерть (кирпич N-P9) нужна и здесь.
    crate::combat::mark_hurt_building(w, i);
}

/// `_misc_DoWallDamage(goHnd, gc_wall_damage_kill)` (miscext2.script:223-255):
/// гибель сегмента стены убивает ВСЕ соседние сегменты в радиусе 1.5 тайла —
/// цепная реакция по стене.
///
/// Отбор буквальный: материал `building` или `woodwall` И
/// `usage ∈ {hardwall, weakwall}` (:236, :243-244). Фильтра по владельцу нет:
/// чужая стена вплотную к своей умрёт тоже.
///
/// Цепь ровно ОДНО звено: `_misc_DoWallDamage` вызывается только из
/// `_misc_DoDamage` при `hp <= 0` (miscext2.script:532-534), а убитым соседям
/// ставится тег смерти напрямую, минуя `_misc_DoDamage`.
pub(crate) fn wall_chain_death(w: &mut World, id: BuildingId) {
    let Some(b) = w.building(id) else { return };
    let class = b.class as usize;
    if !w.building_classes[class].is_wall_usage() {
        return;
    }
    let center = b.pos();
    let r = wall_chain_radius();
    let mask = mmask(crate::class::MATERIAL_BUILDING) | mmask(crate::class::MATERIAL_WOODWALL);
    let mut victims: Vec<BuildingId> = Vec::new();
    for j in 0..w.buildings.len() {
        let other = &w.buildings[j];
        if !other.alive || j as u32 == id.index {
            continue;
        }
        let oc = &w.building_classes[other.class as usize];
        if mask & mmask(oc.material) == 0 || !oc.is_wall_usage() {
            continue;
        }
        if (other.pos() - center).len() > r {
            continue;
        }
        victims.push(BuildingId {
            index: j as u32,
            generation: other.generation,
        });
    }
    for v in victims {
        w.demolish_building(v);
    }
}

/// «Стоп» ЗДАНИЮ (кирпич N-K117).
///
/// Приказ проходит ровно к одному виду построек — к БАШНЕ
/// (`usage = gc_obj_usage_tower`): `readstop.inc:19-20` и одинаковый с ним
/// локальный фильтр `_player_StopSelectedUnits` (player.script:569). Прочим
/// зданиям не происходит ничего — ни действия, ни отказа.
///
/// Что именно делает `_unit_Stop` (unit.script:4767-4774): снимает приказы,
/// обнуляет цель (`_unit_SetSTO(goHnd, 0)`, :4771) и ставит точку ходьбы в
/// своё место. У здания из этого наблюдаемы двое: боевая цель [`crate::building::Building::chase`]
/// и приказ обстрела точки [`crate::building::Building::attack_point`] — те же два поля, что
/// снимает штатный отказ от обстрела [`drop_attack_order`]
/// (`res := 2`, unit.script:8574-8580). Наём и апгрейд `_unit_ClearOrders`
/// у оригинала тоже сносит — это долг, разобранный у
/// [`crate::command::Command::StopBuildings`].
///
/// Возвращает `true`, если приказ был принят (здание живо и это башня).
pub fn stop(w: &mut World, id: BuildingId) -> bool {
    let Some(b) = w.building(id) else {
        return false;
    };
    if w.building_classes[b.class as usize].usage != crate::building::USAGE_TOWER {
        return false;
    }
    let i = id.index as usize;
    w.buildings[i].chase = None;
    w.buildings[i].attack_point = None;
    true
}

/// Переключить ворота (`_misc_OpenCloseGates`, miscext2.script:1637-1777).
///
/// Задержки и «кого пропускать» в оригинале нет: ворота — глобальный
/// переключатель проходимости прямоугольника проёма, одинаковый для всех,
/// включая врага. Возвращает `true`, если состояние изменилось.
///
/// Достроенность цели роли не играет: проём занят с рождения объекта
/// (`initial.inc:287`), поэтому переключатель работает и на недострое.
pub fn set_gate(w: &mut World, id: BuildingId, open: bool) -> bool {
    let Some(b) = w.building(id) else {
        return false;
    };
    if !w.building_classes[b.class as usize].bgate || b.gate_open == open {
        return false;
    }
    // Закрытые ворота ЗАНИМАЮТ клетки проёма, открытые — освобождают.
    w.buildings[id.index as usize].gate_open = open;
    w.set_gate_occupancy(id, if open { -1 } else { 1 });
    true
}

// ---- взрыв обломков при смерти здания (`_unit_DoExplosion`) ------------

/// `RandomExt < 0.33` — вероятность одной из четырёх попыток на полуклетке
/// (unit.script:11477). Проверено грепом: строка ровно эта.
fn debris_chance() -> Fx {
    Fx::from_num(33) / 100
}

/// `gDestructListBuilding` (weapon.script:614-617): два `debrisstone` и один
/// `PUEXPBUILDINGDEATH`, то есть камень выпадает в 2/3 случаев. Порядок
/// списка важен — бросок берёт индекс `floor(RandomExt*count)`
/// (unit.script:11489; `:11490` — это уже `TIntegerList(plist).Get(rnd)`).
fn destruct_list_building() -> [u16; 3] {
    [
        crate::weapon::W_DEBRISSTONE,
        crate::weapon::W_DEBRISSTONE,
        crate::weapon::W_PUEXPBUILDINGDEATH,
    ]
}

/// Взрывается ли здание, умирая (`units/building.inc/ontagstates.inc:309-311`
/// плюс гейты самого `_unit_DoExplosion`, unit.script:11427-11429).
///
/// * достроенное (`iOldEssential = gc_statetag_essential_none`) — да;
///   недострой — только с `visual_stage_2/3`, то есть с прогрессом ≥ 0.5
///   (`docs/spec/revision-lib-sweep.md` §4.4);
/// * слабая стена (`usage = gc_obj_usage_weakwall`) не взрывается никогда
///   (unit.script:11427);
/// * твёрдая стена молчит, когда достроены ворота — `gbool_gui_gatefinished`
///   (unit.script:11429, у нас [`crate::World::gate_finished`]): это
///   сегменты, съеденные апгрейдом, а не убитые. Ветка не покрыта
///   интеграционным тестом: флаг живёт РОВНО один тик и гасится в начале
///   `World::step` (`doprogress.inc:1737`), поставить его снаружи на тот же
///   тик, в который здание умирает, нельзя. Съеденные апгрейдом сегменты и
///   так уходят через `demolish_building` мимо фазы смертей.
fn explodes_on_death(w: &World, bi: usize) -> bool {
    let b = &w.buildings[bi];
    let cls = &w.building_classes[b.class as usize];
    if cls.usage == crate::building::USAGE_WEAKWALL {
        return false;
    }
    if w.gate_finished && cls.usage == crate::building::USAGE_HARDWALL {
        return false;
    }
    b.built || b.build_progress >= Fx::ONE / 2
}

/// `_unit_DoExplosion` (unit.script:11420-11516), ветка зданий: по каждой
/// занятой полуклетке маски коллизии четыре попытки, каждая с вероятностью
/// 0.33, позиция попытки — своя четверть полуклетки, оружие — случайное из
/// `gDestructListBuilding`.
///
/// ```pascal
/// for k:=0 to 3 do
///    if (RandomExt<0.33) then                                   // :11475-11477
///    if (в пределах карты) then begin
///       explX := Floor(2*explX)/2+0.125+(k div 2)*0.25;         // :11480
///       explZ := Floor(2*explZ)/2+0.125+(k mod 2)*0.25;         // :11481
///       ...
///       var rnd : Integer = floor(RandomExt*count);             // :11489
///       _weapon_CreateProjectileByWeaponID(…, RandomExt);       // :11492
/// ```
///
/// **Порядок и ЧИСЛО бросков ГПСЧ те же, что у оригинала.** Бросок «сработала
/// ли попытка» (:11477) делается ВСЕГДА, а внутри сработавшей идут ровно три:
/// высота (`aabbmod`, :11482), индекс оружия в списке (:11489) и `uniqrnd`
/// снаряда ПОСЛЕДНИМ аргументом `_weapon_CreateProjectileByWeaponID`
/// (:11492; сигнатура — weapon.script:1039). Первый и третий у нас холостые:
/// высота взрыва (`explY`, :11488) не нужна — урон плоский
/// ([`crate::projectile::do_round_damage`] меряет расстояние в XZ), а
/// картинка дело клиента; `uniqrnd` снаряда у нас нет вовсе. Броски всё
/// равно делаются: поток ГПСЧ — это состояние мира, и «сэкономленный»
/// бросок сдвинул бы всё, что идёт после взрыва, ничего взамен не дав.
///
/// Расхождения (разбор — `docs/design/nr1e-building-debris.md`):
///
/// * ГПСЧ берётся из [`crate::World::rng`], а `SetRandomKey(floor(uniqrnd*MaxInt))`
///   (:11453) не воспроизводится: наш генератор другой, и поток уже
///   детерминирован и лежит в снапшоте;
/// * клетки берутся из НАШЕГО футпринта
///   ([`crate::building::Footprint::cells_at`]), а не пересчитываются
///   формулой `:11464-11472`: у оригинала ветка чётной ширины
///   (`px + (j+1-w/2)/2`, :11467) сдвинута на полтайла относительно ветки
///   чётной высоты (`pz + (i-h/2)/2`, :11472), и повторять этот перекос
///   значило бы взрывать не те клетки, которые здание у нас занимает;
/// * `ownerweaponind = 0` (:11492) — оригинал берёт вид урона из ПЕРВОГО
///   слота оружия покойника; у нас вид [`crate::class::KIND_NONE`], как у
///   отложенных точек.
pub(crate) fn death_explosion(w: &mut World, id: BuildingId) {
    let bi = id.index as usize;
    if !explodes_on_death(w, bi) {
        return;
    }
    let (anchor, class, owner) = {
        let b = &w.buildings[bi];
        (b.anchor, b.class, b.owner)
    };
    let cells: Vec<(i32, i32)> = w.building_classes[class as usize]
        .footprint
        .cells_at(anchor)
        .collect();
    let list = destruct_list_building();
    let chance = debris_chance();
    let quarter = Fx::ONE / 4;
    let eighth = Fx::ONE / 8;
    for (hx, hz) in cells {
        let base = crate::map::half_cell_center(hx, hz) - V2::new(quarter, quarter);
        for k in 0..4u32 {
            // Бросок делается на КАЖДОЙ попытке, сработала она или нет.
            if crate::projectile::random_unit(w) >= chance {
                continue;
            }
            let at = base
                + V2::new(
                    eighth + Fx::from_num(k / 2) * quarter,
                    eighth + Fx::from_num(k % 2) * quarter,
                );
            // `(explX>=-mapW/2) and (explX<=mapW/2) …` (unit.script:11478):
            // у оригинала начало координат в центре карты, у нас в углу —
            // проверка та же, границы наши.
            if at.x < Fx::ZERO
                || at.y < Fx::ZERO
                || at.x > Fx::from_num(w.map.width())
                || at.y > Fx::from_num(w.map.height())
            {
                continue;
            }
            // :11482 — бросок высоты (`aabbmod`), холостой: см. шапку.
            let _aabbmod = crate::projectile::random_unit(w);
            // :11489 — `rnd := floor(RandomExt*count)`.
            let pick = w.rng.range(list.len() as u64) as usize;
            // :11492 — `uniqrnd` снаряда последним аргументом
            // `_weapon_CreateProjectileByWeaponID` (weapon.script:1039).
            // Тоже холостой: своего `uniqrnd` у наших снарядов нет.
            let _proj_uniqrnd = crate::projectile::random_unit(w);
            crate::projectile::detonate_at(
                w,
                list[pick],
                Some(Target::Building(id)),
                owner,
                crate::class::KIND_NONE,
                at,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::building::gate_passage;

    /// Проём ворот 14 — четыре средних полутайла обеих строк маски
    /// `211112` (miscext2.script:1643-1644, 1719-1724): столбы (`2`) не
    /// трогаются, они в статической маске `.prop`.
    #[test]
    fn gate14_passage_is_four_by_two_half_cells() {
        let cells = gate_passage(14);
        assert_eq!(cells.len(), 8, "6x2 минус два столба в каждой строке");
        let mut sorted = cells.clone();
        sorted.sort_unstable();
        assert_eq!(
            sorted,
            vec![
                (-2, -1),
                (-2, 0),
                (-1, -1),
                (-1, 0),
                (0, -1),
                (0, 0),
                (1, -1),
                (1, 0)
            ]
        );
    }

    /// Вариация 15 — тот же проём, повёрнутый: 2 столбца × 4 средних строки
    /// (miscext2.script:1652-1658).
    #[test]
    fn gate15_passage_is_two_by_four() {
        assert_eq!(gate_passage(15).len(), 8);
        // Диагональные ворота: 16 — 23 клетки, 17 — 12 (маски :1669-1692).
        assert_eq!(gate_passage(16).len(), 23);
        assert_eq!(gate_passage(17).len(), 12);
        // Неизвестная вариация — проёма нет.
        assert!(gate_passage(0).is_empty());
        assert!(gate_passage(5).is_empty());
    }

    /// Скорость догорания: `floor(dt·90)+1` за тик.
    #[test]
    fn slow_death_speed_per_tick() {
        assert_eq!(SLOW_DEATH_SPEED / crate::TICK_RATE as i32 + 1, 5);
        assert_eq!(SLOW_DEATH_HP, 1999);
    }
}
