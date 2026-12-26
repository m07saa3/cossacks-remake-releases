//! Автопоиск священника (`scanmode = 1`): 18 бросков по ячейкам скан-сетки со
//! своими гейтами — ветка оригинала, не пересекающаяся с обычным сканом.

use super::acquire::{LONG_RANGE_TRY_NUM, SCAN_CELL_TILES};
use super::range::{region_reachable, seeks};
use super::*;

/// Автопоиск СВЯЩЕННИКА — `scanmode = 1` (`unit.script:5488-5489`).
///
/// Ветка оригинала другая с самого верха и переносится по шагам:
///
/// 1. `_unit_DoSearchVictim` при `bpriest` НЕ зовёт поиск врага (`:7260`) и
///    доходит до `_unit_SearchVictimOnProgress` (`:5445`) только когда юнит не
///    в hold (`:7286`);
/// 2. **какую из четырёх функций поиска зовёт священник** (`:5495-5512`):
///    `ShotPoints` у него нет, значит не `:5500`; ветка обычного скана
///    `:5502` требует `scanmode <> 1` — ЛОЖНА всегда; «поиск под носом»
///    `:5507` требует того же — тоже ложна; остаётся **`:5510` —
///    `_unit_SearchEnemyScanCellsLongRange` с `trynum = cLongRangeTryNum = 18`
///    (`:5454`)**. Это не перебор всех ячеек квадрата, а 18 БРОСКОВ;
/// 3. бросок (`:4992-4993`): `dx := cellx + floor(1 + random*(cellxmax−cellx))`
///    по окну `_misc_CalcScanCellsMinMax` = `[x1−rx1, x1+rx1]`
///    (`misc.script:2451-2456`), где `rx1 = floor(searchdist/4)+1`
///    (`:5484`). **Единица в формуле даёт слепой угол**: левый столбец и
///    верхняя строка окна не выбираются НИКОГДА — раненый там автопоиском
///    недостижим. Ловушка переносится как есть;
/// 4. гейт ячейки при `scanmode = 1` — только `plmask <> 0` (`:4997`:
///    приоритет `and` над `or` в Паскале делает условие
///    `(IsCorrectScanCellOwner and bisenemy and scanmode<>1) or (scanmode=1
///    and plmask<>0)`, то есть проверки владельца ячейки у священника НЕТ);
///    внутри ячейки (`:4850`) смотрятся объекты ТОЛЬКО СВОЕГО игрока —
///    `myplmask = 1 shl id` (`player.script:116`). **Союзник другого игрока
///    автопоиском не лечится**, хотя приказом игрока — да (`:7842`);
/// 5. перебор объектов ячейки начинается со СЛУЧАЙНОГО индекса
///    (`rndind := floor(random*count)`, `:4872`), и первый же прошедший
///    фильтры объект решает судьбу ячейки: ранен — цель и `break(MAIN)`,
///    полон — `break(MAIN)` вхолостую (`:4931-4935`). Это и есть «священник в
///    толпе здоровых лечит не сразу»;
/// 6. победитель — БЛИЖАЙШИЙ из найденных бросками (`:5005-5010`, `:5025`),
///    и гейт `searchdist` применяется СНАРУЖИ, один раз, уже к нему
///    (`dist < searchdist`, `:5514`). Внутри цикла отсекается только
///    `distSqr > minsearchdistSqr` (`:5003`), у священника это `> 0`.
///
/// Чего в переносе нет: `_misc_GetShotPointsCount`/`ShotPointsAllowShoot`
/// (`:5007`) — у священника точек стрельбы нет вовсе; клипа окна по
/// `gc_scangrid_countx` (`misc.script:2458-2465`) — сетка оригинала
/// фиксирована под мир 640×640 тайлов (`dmscript.global:56-59`) и наших карт
/// не режет, а ячейки за краем карты у нас просто пусты.
///
/// Расхождение, которое честно назвать: ПОРЯДОК объектов внутри ячейки у нас
/// свой (список решётки по тайлам), поэтому «кто именно оборвал ячейку»
/// совпадать с оригиналом не может — совпадает механика и распределение.
#[allow(clippy::too_many_arguments)]
pub(super) fn acquire_priest(
    w: &mut World,
    i: usize,
    grid: &crate::grid::Grid,
    topo: &Topology,
    peace: bool,
    due: bool,
    search: Fx,
) {
    let my_owner = w.units[i].owner;
    let my_pos = w.units[i].pos;
    // «Рукопашный ли» решает `objbase.weapon[i].radiusmax`, а не стат класса
    // (unit.script:6348): `attrangeperc` двигает и эту границу.
    let wrange = crate::upgrade::max_attack_radius_of(w, my_owner, w.units[i].class);
    let is_melee = wrange <= melee_radius();
    let my_region = topo.region_at(my_pos);

    // Удержание уже назначенной цели: та же пара условий, что на входе в атаку
    // (`unit.script:7842`), плюс предел `searchradius` (`:8080-8088`).
    if let Some(tid) = w.units[i].chase {
        let keep = w.target_pos(tid).is_some_and(|pos| {
            heal_target_ok(w, my_owner, tid)
                && (pos - my_pos).len_sq() <= search * search
                && region_reachable(w, i, topo, my_region, is_melee, wrange, pos)
        });
        if keep {
            return;
        }
        w.units[i].chase = None;
    }
    if !seeks(w.units[i].order) {
        return;
    }
    // `standground := bstandground and orders[0] <> move and orders[1] <> move`
    // (`unit.script:7259`): в hold священник поиск не запускает (`:7286`).
    let stand = w.units[i].stand_ground
        && !matches!(w.units[i].order, Order::Move { .. })
        && !matches!(crate::orders::slot(&w.units[i], 1), Order::Move { .. });
    if stand || !due {
        return;
    }
    // Гейт СВОЕЙ ячейки в мирное время (`unit.script:5148`) — общий для всех.
    if peace && !w.peace_cell_ok(my_owner, my_pos) {
        return;
    }

    // Окно ячеек `_misc_CalcScanCellsMinMax(x1, y1, rx1, ...)`
    // (`misc.script:2451-2456`): `left = x1 − rx1`, `right = left + 2·rx1`.
    let (tx0, ty0) = Map::tile_of(my_pos);
    let (x1, y1) = (
        tx0.div_euclid(SCAN_CELL_TILES),
        ty0.div_euclid(SCAN_CELL_TILES),
    );
    // `rx1 := floor(searchdist/gc_scangrid_size)+1` (`unit.script:5484`).
    let rx1 = (search / Fx::from_num(SCAN_CELL_TILES))
        .floor()
        .to_num::<i32>()
        + 1;
    let (left, top) = (x1 - rx1, y1 - rx1);
    let span = (2 * rx1) as u64; // `right − left` = `bottom − top`
                                 // `minsearchdist = objprop.minattackradius` (`:5462`), гейт `distSqr >
                                 // minsearchdistSqr` (`:5003`); у священника это «строго не в своей точке».
    let min_sq = {
        let m = w.classes[w.units[i].class as usize].min_attack_radius();
        m * m
    };
    let mut best: Option<(Fx, u32)> = None;
    let mut cand: Vec<u32> = Vec::new();
    for _ in 0..LONG_RANGE_TRY_NUM {
        // `dx := cellx + floor(1 + random*(cellxmax − cellx))` (`:4992-4993`):
        // единица сдвигает окно вправо-вниз, и левый столбец/верхняя строка
        // не выбираются никогда (слепой угол оригинала).
        let dx = left + 1 + w.rng.range(span) as i32;
        let dy = top + 1 + w.rng.range(span) as i32;
        cand.clear();
        for tx in (dx * SCAN_CELL_TILES)..(dx * SCAN_CELL_TILES + SCAN_CELL_TILES) {
            for ty in (dy * SCAN_CELL_TILES)..(dy * SCAN_CELL_TILES + SCAN_CELL_TILES) {
                for j in grid.iter_tile(&w.map, tx, ty) {
                    if j as usize == i {
                        continue; // `trgHnd <> goHnd` (:4879)
                    }
                    let t = &w.units[j as usize];
                    // `visual_hide` / `essential_none` (:4879).
                    if !t.is_playable() {
                        continue;
                    }
                    // Маска ячейки `myplmask` (:4850) и «не враг» (:4927).
                    if t.owner != my_owner || w.is_enemy(my_owner, t.owner) {
                        continue;
                    }
                    // `bcankill := mmask(цели) and kmask` (:4922): у
                    // священника `kmask = body` (unit.script:1156), значит
                    // ни здания, ни корабли не лечатся.
                    let c = &w.classes[w.units[i].class as usize];
                    if !c.can_kill(w.classes[t.class as usize].material) {
                        continue;
                    }
                    if !region_reachable(w, i, topo, my_region, is_melee, wrange, t.pos) {
                        continue;
                    }
                    cand.push(j);
                }
            }
        }
        if cand.is_empty() {
            continue;
        }
        // Случайный старт перебора ячейки (`:4872`) — и сразу `break`:
        // первый кандидат решает всё (см. док функции, п. 5).
        let start = w.rng.range(cand.len() as u64) as usize;
        let j = cand[start];
        let id = UnitId {
            index: j,
            generation: w.units[j as usize].generation,
        };
        if w.units[j as usize].hp >= target_maxhp(w, Target::Unit(id)) {
            continue; // цел — ячейка не дала ничего (`:4934-4935`)
        }
        let d2 = (w.units[j as usize].pos - my_pos).len_sq();
        if d2 <= min_sq {
            continue; // `distSqr > minsearchdistSqr` (`:5003`)
        }
        if best.is_none_or(|b| (d2, j) < b) {
            best = Some((d2, j));
        }
    }
    // Гейт `searchdist` — СНАРУЖИ поиска и только к победителю
    // (`dist < searchdist`, `:5514`).
    if let Some((_, j)) = best.filter(|(d2, _)| *d2 < search * search) {
        w.units[i].chase = Some(Target::Unit(UnitId {
            index: j,
            generation: w.units[j as usize].generation,
        }));
        w.units[i].weapon_ready = true;
    }
}
