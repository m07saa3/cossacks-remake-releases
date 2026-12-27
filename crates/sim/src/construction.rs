//! Стройка зданий крестьянами: фундамент, точки строителя, удар молотком.
//!
//! Реверс (пути от `data\` Steam-копии; спека — `docs/spec/build-by-peasants.md`,
//! осознанные расхождения — `docs/design/m4-construction.md`):
//!
//! * здание НЕ производится, а ставится игроком как фундамент:
//!   `_player_ConstructBuildingList` (player.script:1478-1585) списывает цену
//!   ЦЕЛИКОМ и создаёт объект с `bbuilt = False`, `buildprogress = 0`,
//!   `hp = 10` (player.script:1496-1499);
//! * прогресс — это НОРМИРОВАННЫЙ HP: `buildprogress = hp / maxhp`
//!   (`_unit_ControlBuildProgress`, unit.script:6583-6590), а растёт он только
//!   «ударом молотком» в конце цикла анимации `construct`
//!   (units/unit.inc/onaclanimationreachedconstruct.inc:26-37):
//!   `delta = gc_buildtime_progressperhit / objbase.buildtime`,
//!   `deltahp = round(maxhp * delta)`;
//! * потолок одновременных строителей задаёт не формула, а ЧИСЛО ТОЧЕК
//!   СТРОИТЕЛЯ вокруг контура маски (`_unit_CalcBuilderPoints`,
//!   unit.script:8702-9060; шаг `gc_BuilderDist = 1.0`, потолок
//!   `gc_MaxBuilderCount = 30` — dmscript.global:159-160);
//! * деньги не возвращаются НИКОГДА: парной `Return`-функции к
//!   `_unit_ApplyCostByID` (unit.script:5726-5762) во всей `data` нет — ни при
//!   сносе недостроя, ни при разрушении;
//! * цена растёт как `pow(costpercent/100, counter.all)`
//!   (`_unit_GetCostByID`, unit.script:5656-5690), причём счётчик растёт УЖЕ НА
//!   ФУНДАМЕНТЕ (unit.script:3844-3847).
//!
//! # Наши решения там, где в скриптах числа нет
//!
//! 1. **Период удара — 0.429 с ≈ 137/16 тика** (замер и разбор гипотез —
//!    `docs/spec/observed-timings.md` §4.1.1). Скрипты его не задают: событие
//!    приходит по концу цикла анимации `construct`
//!    (animations/acl/peasant.acl:2245-2253), то есть период = длина цикла
//!    × такт актёра. 137/16 тика — не целое, поэтому счётчик [`HIT_PERIOD_16`]
//!    считается в ШЕСТНАДЦАТЫХ тика: период чередуется 8/9/9/8/9…, средний —
//!    точно 8.5625.
//! 2. **Фазировка нескольких строителей** (спека §9.2): у каждого свой
//!    накопитель, стартующий с момента прихода на точку. Это ровно то, что
//!    предлагает спека, и это детерминированно.

use crate::building::{self, BuildingId, PlaceError, USAGE_MINE};
use crate::class::NUM_RESOURCES;
use crate::economy::{RES_COAL, RES_FOOD, RES_GOLD, RES_IRON, RES_STONE, RES_WOOD};
use crate::fx::{Fx, V2};
use crate::world::{NodeId, Order, UnitId, World};

/// HP фундамента в момент создания (player.script:1498).
pub const FOUNDATION_HP: i32 = 10;

/// Период удара молотком в ШЕСТНАДЦАТЫХ тика: **0.428125 с = 137/16 тика**.
///
/// Удар приходит по КОНЦУ цикла анимации `construct`, значит период — это
/// длина цикла, помноженная на такт актёра:
///
/// * цикл `construct` — 13 кадров 186..198 включительно
///   (`data/animations/aaf/peaaus.aaf:17`, все восемь `pea*.aaf` идентичны);
/// * такт актёра — `Interval = 33` мс (`data/actors/ref/refobj.actor:82`,
///   он же `fps = 30` в заголовке `.oss`);
/// * 13 × 33 мс = **0.429 с**, при 20 Гц это 8.58 тика ⇒ 137/16 = 0.428125 с
///   (мимо на 0.2 %, ближе целым числом шестнадцатых не подойти).
///
/// Живой замер на оригинале (два независимых прогона на разных скоростях
/// игры, автокорреляция кадров) дал **0.4290 ± 0.0008 с** — совпадение с
/// 13 × 33 мс до 0.02 %. Разбор, таблица гипотез и рецепт замера —
/// `docs/spec/observed-timings.md` §4.1.1.
///
/// ЛОВУШКА, на которой промахнулись три прежние гипотезы (0.359375 / 0.375 /
/// 0.40625 с): `gc_frames_to_time = 0.03125` (1/32 с,
/// `dmscript.global:172-175`) — это конвертация кадров в секунды для
/// СКРИПТОВ, а анимация крутится по такту АКТЁРА (30 fps). Считать период
/// удара через `gc_buildtime_progressperhit` или через 32 fps — ошибка.
/// Побочное следствие: одиночный крестьянин строит здание НЕ ровно за
/// `objbase.buildtime` секунд, а на ~19 % дольше (у `aushou` 37.2 с против
/// 31.25 с) — так в оригинале и есть, замер это и показал.
pub const HIT_PERIOD_16: u16 = 137;

/// Сколько шестнадцатых тика прибавляет один тик.
const TICK_16: u16 = 16;

/// HP за удар при ремонте ГОТОВОГО здания: `gc_gameplay_repairhp = 20`
/// (dmscript.global:211, onaclanimationreachedconstruct.inc:40-41). При периоде
/// удара [`HIT_PERIOD_16`] это 46.7 hp/с одним крестьянином — замер оригинала
/// 20 hp / 0.429 с ≈ 46.6 hp/с (`docs/spec/walls.md` §12.6). Ремонт — тот же
/// приказ [`crate::Order::Build`] с флагом `repair`, см. [`hit`].
pub const REPAIR_HP: i32 = 20;

/// Насколько близко к точке строителя надо подойти, чтобы начать бить.
/// `GetGameObjectEpsilonDistanceByHandle` (unit.script:9491) — четверть
/// тайла для стандартного юнита (objects/ref/refunit.prop:178).
/// Обычно не срабатывает вовсе: движение доводит юнита ТОЧНО в цель.
fn reach_eps() -> Fx {
    Fx::ONE / 4
}

// ---- Цена --------------------------------------------------------------

/// `counter.all[cid][id]` для здания: счётчик растёт уже на фундаменте
/// (unit.script:3844-3847) и падает при разрушении (unit.script:3884),
/// поэтому это ровно число ЖИВЫХ зданий класса у игрока — достроенных и нет.
pub fn building_count(w: &World, owner: u8, class: u16) -> i64 {
    w.buildings
        .iter()
        .filter(|b| b.alive && b.owner == owner && b.class == class)
        .count() as i64
}

/// Цена здания при `count` уже имеющихся экземплярах:
/// `floor(objbase.price[i] * pow(costpercent/100, count))` с клипом 20000
/// (`_unit_GetCostByID`, unit.script:5656-5690). `costpercent = 100` (и 0,
/// который движок трактует как 100 — unit.script:484-487) даёт плоскую цену.
///
/// База — `objbase` ВЛАДЕЛЬЦА ([`crate::upgrade::price_of`]), поэтому
/// `priceperc` по зданию доезжает и сюда; отсюда же владелец в сигнатуре.
pub fn building_cost_for_count(
    w: &World,
    owner: u8,
    class: u16,
    count: i64,
) -> [i64; NUM_RESOURCES] {
    let Some(bc) = w.building_classes.get(class as usize) else {
        return [0; NUM_RESOURCES];
    };
    let price = crate::upgrade::price_of(w, owner, true, class);
    let base = crate::production::COST_PERCENT_BASE;
    if bc.cost_percent == base || bc.cost_percent == 0 || count <= 0 {
        return price;
    }
    let ratio = Fx::from_num(bc.cost_percent) / Fx::from_num(base);
    let m = crate::production::pow_capped(
        ratio,
        count as u64,
        Fx::from_num(crate::production::COST_MODIFIER_CAP),
    );
    let mut out = [0i64; NUM_RESOURCES];
    for (slot, p) in out.iter_mut().zip(price.iter()) {
        *slot = (Fx::from_num(*p) * m).floor().to_num::<i64>();
    }
    out
}

/// Текущая цена здания для игрока (счётчик берётся из мира).
pub fn building_cost(w: &World, owner: u8, class: u16) -> [i64; NUM_RESOURCES] {
    building_cost_for_count(w, owner, class, building_count(w, owner, class))
}

// ---- Соседство ресурсов при постановке ---------------------------------

/// `envRad` клика по карте: 0.5 у обычного здания, 0 у шахты
/// (gui/menu.inc/onmousedown.inc:240,247).
fn env_rad(usage: i64) -> Fx {
    if usage == USAGE_MINE {
        Fx::ZERO
    } else {
        Fx::ONE / 2
    }
}

/// Минимальная дистанция до объекта ресурса по КАЖДОЙ оси и признак «это
/// месторождение» (у него своя диагональная поблажка); None — этот вид
/// ресурса постановке не мешает (`_misc_CanPlaceBuilding`, misc.script:5002-5037).
///
/// Дерево не мешает НИКОГДА: ветка `if (not nearBuild)` мертва, потому что
/// `nearBuild` взводится безусловным `if True or …` (misc.script:4658-4661).
fn res_min_dist(kind: u8, env: Fx, mine: Option<Fx>) -> Option<(Fx, bool)> {
    match kind {
        RES_WOOD => None,
        RES_STONE => Some((env + Fx::from_num(45) / 100, false)),
        RES_FOOD => Some((env + Fx::ONE / 2, false)),
        RES_GOLD | RES_IRON | RES_COAL => mine.map(|m| (m, true)),
        _ => None,
    }
}

/// `gc_path_minemincoldist = 3.24` (dmscript.global:45) — `mineRad` обычного
/// здания; шахта зовёт проверку с `mineRad = -1`, то есть без неё вовсе
/// (gui/menu.inc/onmousedown.inc:240).
fn mine_rad(usage: i64) -> Option<Fx> {
    (usage != USAGE_MINE).then(|| Fx::from_num(324) / 100)
}

/// Диагональная поблажка для месторождений: при угле больше 44° к обеим осям
/// обе дистанции увеличиваются на 1.5 (`misc.script:5023-5029`).
/// Условие `min(angle_x, angle_z) > 44°`
/// при неотрицательных дистанциях равносильно `44° < atan(dy/dx) < 46°`,
/// то есть `dx*tan44 < dy < dx*tan46`; тангенсы взяты десятичными, чтобы
/// обойтись без тригонометрии.
fn diagonal_to_mine(dx: Fx, dy: Fx) -> bool {
    const TAN44_NUM: i128 = 9_656_887;
    const TAN46_NUM: i128 = 10_355_303;
    const DEN: i128 = 10_000_000;
    // До сборки решётки после снапшота сюда попадают и дальние залежи.
    // Уже 215 * DEN не помещается в Fx. Общий масштаб Q32.32 сокращается.
    let x = i128::from(dx.to_bits());
    let y_scaled = i128::from(dy.to_bits()) * DEN;
    x * TAN44_NUM < y_scaled && y_scaled < x * TAN46_NUM
}

/// Мешает ли объект ресурса поставить здание (`tries = 1`,
/// misc.script:5002-5037). Обход — по возрастанию индекса (детерминизм).
///
/// Радиуса у проверки НЕТ, правило чисто по-осевое. `_misc_CanPlaceBuilding`
/// зовёт список с `bcheckdist = False` (misc.script:5004), а
/// `_misc_MakeListEnvironmentInRadius` фильтрует по расстоянию только при
/// `bcheckdist` (misc.script:2719); без него список — коробка ячеек ресурсной
/// решётки `floor(r/gc_resgrid_size)+1` при `gc_resgrid_size = 4`
/// (misc.script:2687, dmscript.global:63), заведомо надмножество квадрата со
/// стороной `2*dist` при любом нашем `dist <= 3.24`.
///
/// Шахта освобождается ТОЛЬКО от руды: у неё `envRad = 0`, `mineRad = -1`,
/// поэтому `renvminerad = MaxFloat(0, -1) = 0 >= 0` — проход выполняется
/// (misc.script:4662, :5002), камень даёт `0+0.45`, еда `0+0.5`, а руду
/// отсекает `dist >= 0` (misc.script:5029).
pub(crate) fn resource_in_way(
    w: &World,
    footprint: &building::Footprint,
    anchor: (i32, i32),
    usage: i64,
) -> bool {
    let env = env_rad(usage);
    let mine = mine_rad(usage);
    // `if (tries=1) and (renvminerad>=0)` — renvminerad = MaxFloat(env, mine).
    if mine.unwrap_or(env).max(env) < Fx::ZERO {
        return false;
    }
    // Радиус запроса к решётке окружения: у оригинала это `renvminerad`,
    // с которым зовётся `_misc_MakeListEnvironmentInRadius`
    // (misc.script:5004). Окно ячеек шире самого радиуса на целую ячейку
    // (`floor(r/4)+1`, :2687), поэтому «по-осевое» правило ниже видит всех
    // кандидатов: наибольшая осевая нужда — 3.24 тайла плюс диагональная
    // добавка 1.5, то есть заведомо меньше 4.
    let radius = mine.unwrap_or(env).max(env);
    let mut hit = false;
    for (hx, hz) in footprint.cells_at(anchor) {
        if hit {
            break;
        }
        let c = building::half_cell_center(hx, hz);
        w.for_each_node_near(c, radius, |i| {
            if hit {
                return;
            }
            let n = &w.nodes[i as usize];
            if !n.alive {
                return;
            }
            let Some((need, is_mine)) = res_min_dist(n.kind, env, mine) else {
                return;
            };
            if need < Fx::ZERO {
                return;
            }
            let d = n.pos - c;
            let (mut dx, mut dy) = (d.x.abs(), d.y.abs());
            if is_mine && diagonal_to_mine(dx, dy) {
                let bonus = Fx::from_num(3) / 2;
                dx += bonus;
                dy += bonus;
            }
            if dx < need && dy < need {
                hit = true;
            }
        });
    }
    hit
}

/// Зачистка футпринта при закладке фундамента (player.script:1501-1555):
/// сносятся ДЕРЕВЬЯ (`gc_resource_type_wood`) — камень, еда и месторождения
/// остаются (фильтр по типу с `continue`, player.script:1543-1544). Для шахт
/// зачистки нет вовсе (player.script:1502).
pub(crate) fn clear_trees_at(w: &mut World, class: u16, anchor: (i32, i32)) {
    let bc = &w.building_classes[class as usize];
    if bc.usage == USAGE_MINE {
        return;
    }
    // 0.25*3 по каждой оси от центра клетки (player.script:1549).
    let r = Fx::from_num(3) / 4;
    // Зачистка — единственное место с раскладкой player.script:1516-1519:
    // при чётной ширине маски она на полтайла правее коллизионной.
    let cells: Vec<(i32, i32)> = bc.footprint.cells_at_construct(anchor).collect();
    let mut doomed: Vec<NodeId> = Vec::new();
    for (hx, hz) in cells {
        let c = building::half_cell_center(hx, hz);
        for (i, n) in w.nodes.iter().enumerate() {
            if !n.alive || n.kind != RES_WOOD {
                continue;
            }
            if (n.pos.x - c.x).abs() < r && (n.pos.y - c.y).abs() < r {
                let id = NodeId {
                    index: i as u32,
                    generation: n.generation,
                };
                if !doomed.contains(&id) {
                    doomed.push(id);
                }
            }
        }
    }
    for id in doomed {
        w.remove_node(id);
    }
}

// ---- Приказ на постройку ------------------------------------------------

/// `_player_ConstructBuildingList` (player.script:1478-1585): проверка цены,
/// проверка места, списание, фундамент, зачистка деревьев, раздача приказов.
/// Любой отказ — БЕЗ каких-либо эффектов (ни объекта, ни приказа, ни
/// сообщения, player.script:1484).
///
/// `bClearOrders` (седьмой аргумент оригинала, `(not GetGUIShiftStateShift)`,
/// onmousedown.inc:253) влияет ТОЛЬКО на приказ крестьянам: он доезжает до
/// `_player_OrderUnitsToBuild` (player.script:1562) и больше никуда. Котлован,
/// списание цены и зачистка деревьев от Shift не зависят.
pub(crate) fn construct(
    w: &mut World,
    owner: u8,
    class: u16,
    pos: V2,
    builders: &[UnitId],
    clear: bool,
) {
    construct_at(w, owner, class, pos, builders, clear);
}

/// То же самое, но с хэндлом заложенного котлована: `_player_ConstructBuildingList`
/// возвращает `trgHnd`, и ИИ по нему заводит стройплощадку
/// (`EAI:3438-3441`); отказ — `trgHnd = 0`, то есть [`None`].
pub(crate) fn construct_at(
    w: &mut World,
    owner: u8,
    class: u16,
    pos: V2,
    builders: &[UnitId],
    clear: bool,
) -> Option<BuildingId> {
    w.building_classes.get(class as usize)?;
    // Доступность постройки: `unitlock` (второй дипцентр) и требования
    // (`_player_CheckAccessControlRequirements`, player.script:326-449) —
    // серверная ветка приёма приказа «строить», readconstruct.inc:34, 54-56.
    // Отказ БЕЗ эффектов, как и прочие отказы этой функции.
    if !crate::access::construct_access(w, owner, class).is_ok() {
        return None;
    }
    // `_unit_CanApplyCostByID` на входе `_player_ConstructBuildingList`
    // (player.script:1484): у БОТА цена здесь тоже завышена на +300 еды и +25
    // золота (unit.script:5704-5710) — иначе котлован встал бы там, где
    // оригинал возвращает `trgHnd = 0` и сбрасывает проект. Платится при этом
    // ГОЛАЯ цена (`_unit_ApplyCostByID`, player.script:1490).
    let cost = building_cost(w, owner, class);
    if !w.can_apply_cost(owner, &cost) {
        return None;
    }
    // Позиция НЕ зажимается в карту: маска, вылезшая за край, — отказ
    // (misc.script:4964), а не постройка у границы.
    if w.check_site_wall(owner, class, pos, &[], &[]).is_err() {
        return None;
    }
    if !w.try_pay_price(owner, cost) {
        return None;
    }
    // `_unit_ApplyCostByID`, ветка `bbuilding` (unit.script:5743-5750):
    // фундамент платит СРАЗУ (player.script:1484-1490), поэтому и статистика
    // растёт при закладке, а не по достройке.
    w.stat_mut(owner)
        .add_spent(crate::stats::Spend::Buildings, &cost, 1);
    let Ok(id) = w.place_foundation(owner, class, pos) else {
        // Место проверено строкой выше — сюда не попадаем; отката цены в
        // оригинале всё равно нет, поэтому «нет объекта» лучше двойных правил.
        return None;
    };
    clear_trees_at(w, class, w.buildings[id.index as usize].anchor);
    order_units_to_build(w, id, builders, clear);
    Some(id)
}

/// `_player_OrderUnitsToBuild` (player.script:1099-1244) + `_unit_OrderBuild`
/// (unit.script:9270-9378): крестьяне расходятся по свободным точкам
/// строителя, ближайшие получают точки первыми.
///
/// `clear` — тот самый `bClearOrders`: ПКМ без Shift заменяет все приказы
/// крестьянина, ПКМ с Shift дописывает стройку в очередь
/// (`(not GetGUIShiftStateShift)`, onmousedown.inc:730). По M4-worker-stop
/// вставка в [`crate::orders`] прекращает активную добычу, сохраняя при Shift
/// явно поставленную будущую добычу.
///
/// Регион-гейт (unit.script:9313) ЕСТЬ (пакет «Долги-Ядро-1»): крестьянин за
/// стеной/водой точку строителя не берёт — [`get_build_points`].
pub(crate) fn order_units_to_build(
    w: &mut World,
    target: BuildingId,
    units: &[UnitId],
    clear: bool,
) {
    order_units(w, target, units, false, clear);
}

/// Общее тело `_player_OrderUnitsToBuild`: у ОРИГИНАЛА `bRepair` меняет ТОЛЬКО
/// тип приказа (player.script:1225-1229) — ни раздача точек, ни цикл
/// перенаправления по кластеру от него не зависят (:1206-1231 гейтится `bwall`,
/// а не `bRepair`).
///
/// У нас цикл перенаправления от него ЗАВИСИТ: предикат сегмента читает вторую
/// половину условия (`hp < maxhp`) только у ремонта — отступление
/// `repair-chain-damaged-segment`, разбор в `wall::wall_needs_work` и
/// `docs/design/walls-build.md` §13.2. Раздача точек по-прежнему не зависит.
fn order_units(w: &mut World, target: BuildingId, units: &[UnitId], repair: bool, clear: bool) {
    let mut leftover = get_build_points(w, target, units, repair, clear);
    // Цикл перенаправления (player.script:1214-1231): лишние крестьяне уходят
    // на соседние сегменты кластера. Только для СТЕН — у обычного здания
    // лишние остаются при своих делах (:1214 проверяет `bwall`).
    let is_wall = w
        .building(target)
        .is_some_and(|b| w.building_classes[b.class as usize].is_wall());
    if !is_wall {
        return;
    }
    let mut next = target;
    let mut tries = 0;
    while !leftover.is_empty() {
        tries += 1;
        let Some(n) = crate::wall::next_for_work_for_builders(w, next, repair, &leftover) else {
            break;
        };
        next = n;
        // Вложенная `GetBuildPoints` захватывает тот же `bClearOrders`
        // (player.script:1156, 1226): перенаправленный крестьянин стирает
        // очередь ровно тогда же, когда стёр бы её на исходном сегменте.
        leftover = get_build_points(w, next, &leftover, repair, clear);
        // `tryCount > 50` (player.script:1228) — потолок оригинала.
        if tries > 50 {
            break;
        }
    }
}

/// ПКМ по своему зданию (onmousedown.inc:724-732) — ОДНА кнопка на стройку и
/// на ремонт: `_player_OrderUnitsToBuild(..., bRepair = TObj(pobj).bbuilt, …)`
/// (:730). Тип приказа выбирает не игрок, а состояние цели:
///
/// * недострой (`not bbuilt`) → `build`, обычная стройка по `buildtime`
///   (спека §12.8 п.25);
/// * достроенное и повреждённое (`hp < maxhp`) → `repair`, плоские 20 hp;
/// * целое здание → приказа нет вовсе, предикат `(not bbuilt) or (hp < maxhp)`
///   ложен (:727-728), ПКМ уходит в ветку «зайти внутрь» (§12.8 п.26).
///
/// Перенаправление «ёлочкой» по кластеру работает и здесь, и после N-K25 оно у
/// ремонта НЕ пусто: цепочка берёт и повреждённые сегменты — отступление
/// `repair-chain-damaged-segment`, см. `wall::wall_needs_work`.
pub(crate) fn order_units_to_repair(
    w: &mut World,
    target: BuildingId,
    units: &[UnitId],
    clear: bool,
) {
    let Some(b) = w.building(target) else {
        return;
    };
    let maxhp = w.building_classes[b.class as usize].maxhp;
    let (built, hp) = (b.built, b.hp);
    if built && hp >= maxhp {
        return;
    }
    order_units(w, target, units, built, clear);
}

/// `GetBuildPoints` (player.script:1156-1210): раздать точки строителя;
/// возвращает тех, кому точки не хватило (`gOrderUnitsList`, :1206-1207).
///
/// `repair` — только ТИП приказа (`_unit_OrderBuild`, unit.script:9364-9371);
/// гейта по `bbuilt`/`hp` внутри `_player_OrderUnitsToBuild` нет вовсе, он
/// живёт на клике (см. [`order_units_to_repair`]). Ниже оставлены две
/// страховки от заведомо мёртвого приказа, которые оригинал снимает первым же
/// `_unit_TryBuild` (unit.script:9416, :9443): приказ `build` на готовое и
/// приказ `repair` на целое.
fn get_build_points(
    w: &mut World,
    target: BuildingId,
    units: &[UnitId],
    repair: bool,
    clear: bool,
) -> Vec<UnitId> {
    let Some(b) = w.building(target) else {
        return Vec::new();
    };
    let (owner, class) = (b.owner, b.class);
    if repair {
        let maxhp = w.building_classes[class as usize].maxhp;
        if b.built && b.hp >= maxhp {
            return Vec::new();
        }
    } else if b.built {
        return Vec::new();
    }
    let bc = &w.building_classes[class as usize];
    let offsets = b.builder_offsets(bc);
    let n_points = offsets.len();
    let custom_wall = b.custom_wall_points(bc).is_some();
    let aligned = b.aligned_pos(bc);
    let points: Vec<V2> = offsets.iter().map(|p| aligned + *p).collect();

    // Таблица только этой выдачи (player.script:1137-1159). Снаружи точку
    // занимает лишь action_build того же типа с точным STP (unit.script:9319-9333).
    let mut taken = vec![false; n_points];
    let mut taken_goals: Vec<_> = working_goals(w, target)
        .filter_map(|(goal, r)| (r == repair).then_some(goal))
        .collect();

    // unit.script:9313 — регион именно мировой точки строителя.
    let mut topo = std::mem::take(&mut w.scratch.topology);
    topo.ensure(&w.map);
    let reachable: Vec<_> = points
        .iter()
        .map(|p| builder_goal(&w.map, &topo, *p, custom_wall))
        .collect();
    // Кандидаты: только живые крестьяне того же владельца
    // (player.script:1164 — прочее выделение молча игнорируется).
    let mut cand: Vec<(Fx, u32)> = Vec::new();
    let mut gen: Vec<(u32, u32)> = Vec::new();
    for id in units {
        let Some(u) = w.unit(*id) else {
            continue;
        };
        gen.push((id.index, id.generation));
        if u.owner != owner || !w.classes[u.class as usize].is_peasant() {
            continue;
        }
        // Один и тот же юнит в списке дважды не должен занять две точки
        // (в оригинале список — выделение игрока, дублей в нём нет).
        if cand.iter().any(|(_, i)| *i == id.index) {
            continue;
        }
        // `dist := dist+(ordcount*100000)` (player.script:1126): «units with
        // less build orders are first prior». `ordcount` — число ЗАНЯТЫХ
        // слотов с головы очереди (:1115-1121), у нас [`crate::orders::len`].
        // До появления очереди слагаемое считали нулевым; теперь оно честное
        // и решает, кому из крестьян достанется ближняя точка строителя.
        let ordcount = Fx::from_num(crate::orders::len(u) as i64 * 100_000);
        cand.push(((u.pos - aligned).len() + ordcount, id.index));
    }
    // Сортировка по расстоянию (player.script:1109-1131); tie-break — индекс
    // юнита: порядок обязан быть детерминированным.
    cand.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));

    let mut leftover: Vec<UnitId> = Vec::new();
    for (_, index) in cand {
        let Some(u) = w.units.get(index as usize) else {
            continue;
        };
        let pos = u.pos;
        // Повторный щелчок сохраняет голову и хвост. При совпадении двух
        // STP второй занимает первую свободную запись (player.script:1183-1204).
        let existing = match u.order {
            Order::Build {
                target: t, goal, ..
            } if t == target => reachable
                .iter()
                .position(|entry| entry.is_some_and(|(p, _)| within_builder_eps(p, goal)))
                .map(|i| (i, goal)),
            _ => None,
        };
        if let Some((i, goal)) = existing {
            if !taken[i] {
                taken[i] = true;
            } else if let Some(free) = taken.iter_mut().find(|slot| !**slot) {
                *free = true;
            }
            taken_goals.push(goal);
            continue;
        }
        // Ближайшая свободная точка, строгое `<` — первый индекс при равенстве
        // (unit.script:9355-9360).
        let mut best: Option<(Fx, usize)> = None;
        for (i, entry) in reachable.iter().enumerate() {
            if taken[i] {
                continue;
            }
            let Some((goal, region)) = entry else {
                continue;
            };
            if topo.region_at(pos) != Some(*region) || taken_goals.contains(goal) {
                continue;
            }
            let d = (points[i] - pos).len_sq();
            if best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, i));
            }
        }
        // Свободных точек нет — крестьянин попадает в очередь на соседний
        // сегмент (player.script:1206-1207). У обычного здания эта очередь
        // никуда не идёт: он просто остаётся при своих делах.
        let Some((_, i)) = best else {
            let generation = gen
                .iter()
                .find(|(ix, _)| *ix == index)
                .map_or(0, |(_, g)| *g);
            leftover.push(UnitId { index, generation });
            continue;
        };
        taken[i] = true;
        let goal = reachable[i].unwrap().0;
        taken_goals.push(goal);
        let unit = &mut w.units[index as usize];
        if crate::orders::add(
            unit,
            Order::Build {
                target,
                point: i as u16,
                goal,
                cooldown: 0,
                working: false,
                repair,
            },
            clear,
            false,
        ) {
            unit.chase = None;
            unit.stand_ground = false;
        }
    }
    w.scratch.topology = topo;
    leftover
}

/// У стены точка cfg должна принадлежать региону до проекции движения
/// (unit.script:8654, 9313). Для обычного здания действует прежнее
/// допущение проекции на свободную полуклетку, даже если исходной нет в регионе.
fn builder_goal(
    map: &crate::Map,
    topo: &crate::topology::Topology,
    point: V2,
    custom_wall: bool,
) -> Option<(V2, u16)> {
    let goal = if map.blocked_at(point) {
        map.nearest_free(point, crate::movement::FREE_SEARCH_R)?
    } else {
        point
    };
    let region = topo.region_at(goal)?;
    if custom_wall && topo.region_at(point) != Some(region) {
        return None;
    }
    Some((goal, region))
}

/// STO цели и действие build представлены активной головой с working=true.
fn working_goals(w: &World, target: BuildingId) -> impl Iterator<Item = (V2, bool)> + '_ {
    w.units.iter().filter_map(move |u| match u.order {
        Order::Build {
            target: t,
            goal,
            repair,
            working: true,
            ..
        } if u.alive && t == target => Some((goal, repair)),
        _ => None,
    })
}

fn within_builder_eps(a: V2, b: V2) -> bool {
    (a - b).len_sq() < reach_eps() * reach_eps()
}

/// На подходе и при одновременном приходе сравниваем STP действующих
/// строителей без фильтра по типу приказа (unit.script:9484-9495).
fn occupied_by_worker(w: &World, target: BuildingId, goal: V2) -> bool {
    working_goals(w, target).any(|(other, _)| within_builder_eps(other, goal))
}

/// Готовую цель передаём обычному завершению, включая шахты и стены
/// (unit.script:9416-9455). Уже работающий остаётся на своей точке.
pub(crate) fn check_approach(w: &mut World, index: usize) -> bool {
    let Order::Build {
        target,
        goal,
        repair,
        working: false,
        ..
    } = w.units[index].order
    else {
        return false;
    };
    let Some(b) = w.building(target) else {
        return false;
    };
    !work_done(w, b, repair)
        && (w.map.blocked_at(goal) || occupied_by_worker(w, target, goal))
        && retarget_build(w, index)
}

fn work_done(w: &World, b: &crate::building::Building, repair: bool) -> bool {
    if repair {
        b.hp >= w.building_classes[b.class as usize].maxhp
    } else {
        b.built
    }
}

/// unit.script:9436–9437,9453–9454,9503–9512, miscext.script:339–350.
/// Завершение и отказ на подходе к стене передают один и тот же результат.
/// Только при найденном сегменте выдаём приказ с очисткой очереди.
fn finish_build(w: &mut World, index: usize, target: BuildingId, repair: bool) {
    crate::orders::finish(&mut w.units[index]);
    let wall = w
        .building(target)
        .is_some_and(|b| w.building_classes[b.class as usize].is_wall());
    if wall {
        let me = UnitId {
            index: index as u32,
            generation: w.units[index].generation,
        };
        if let Some(next) = crate::wall::next_for_work_for_builders(w, target, repair, &[me]) {
            order_units(w, next, &[me], repair, true);
        }
    }
}

/// Перевыбор на свободную мировую точку (unit.script:9484-9519).
/// Сохраняем хвост очереди: меняется STP текущего приказа.
/// Возвращает true, если места не нашлось и голову сняли.
fn retarget_build(w: &mut World, index: usize) -> bool {
    let Order::Build {
        target,
        repair,
        working: false,
        ..
    } = w.units[index].order
    else {
        return false;
    };
    let Some(b) = w.building(target) else {
        crate::orders::finish(&mut w.units[index]);
        return true;
    };
    let bc = &w.building_classes[b.class as usize];
    let aligned = b.aligned_pos(bc);
    let offsets = b.builder_offsets(bc);
    let custom_wall = b.custom_wall_points(bc).is_some();
    let pos = w.units[index].pos;
    let mut topo = std::mem::take(&mut w.scratch.topology);
    topo.ensure(&w.map);
    let region = topo.region_at(pos);
    let occupied: Vec<_> = working_goals(w, target).map(|(goal, _)| goal).collect();
    let mut best = None;
    for (i, p) in offsets.iter().enumerate() {
        let point = i as u16;
        let world = aligned + *p;
        let Some((goal, point_region)) = builder_goal(&w.map, &topo, world, custom_wall) else {
            continue;
        };
        // unit.script:8656-8669 — сравниваем фактические цели после проекции.
        if Some(point_region) != region || occupied.iter().any(|g| within_builder_eps(*g, goal)) {
            continue;
        }
        let dist = (world - pos).len_sq();
        if best.is_none_or(|(d, _, _)| dist < d) {
            best = Some((dist, point, goal));
        }
    }
    w.scratch.topology = topo;
    if let Some((_, point, goal)) = best {
        w.units[index].order = Order::Build {
            target,
            repair,
            point,
            goal,
            cooldown: 0,
            working: false,
        };
        w.units[index].track_end = None;
        false
    } else {
        finish_build(w, index, target, repair);
        true
    }
}
// ---- Фаза тика ----------------------------------------------------------

/// Стройка: удары строителей, затем `_unit_ControlBuildProgress` по каждому
/// недострою (units/building.inc/nothing.inc:293-307). Обход — по возрастанию
/// индекса (детерминизм).
pub(crate) fn run(w: &mut World, rejected: &mut Vec<usize>) {
    // Движение уже собрало отсортированные индексы. Отказы при самом
    // прибытии тоже нужно передать фазе посадки (miscext.script:339–350).
    let approaching = rejected.len();
    for i in 0..w.units.len() {
        if !w.units[i].alive {
            continue;
        }
        let Order::Build {
            target,
            point,
            goal,
            cooldown,
            working,
            repair,
        } = w.units[i].order
        else {
            continue;
        };
        // unit.script:9503-9515 — после отказа на подходе новый приказ
        // получит свой проход на следующем тике.
        if rejected[..approaching].binary_search(&i).is_ok() {
            continue;
        }
        // Цель исчезла — приказ снимается (gc_result_trybuild_targetnotvalid,
        // unit.script:9406).
        let Some(b) = w.building(target) else {
            crate::orders::finish(&mut w.units[i]);
            continue;
        };
        let class = b.class;
        // Конец работы — две ветки `_unit_TryBuild` (unit.script:9416-9455):
        // приказ `build` кончается по `bbuilt` (:9416), приказ `repair` — по
        // `hp >= maxhp` (:9443). Всё остальное продолжает бить — в том числе
        // приказ `repair` на НЕДОСТРОЕ, который просто строит (§12.8 п.25).
        // Шахта — третья ветка: достроивший её крестьянин СРАЗУ идёт
        // внутрь работать (:9418-9423), см. ниже.
        if work_done(w, b, repair) {
            // Стена — особый случай: `_unit_TryBuild` возвращает
            // `gc_result_trybuild_buildwall` (unit.script:9436-9437 у стройки и
            // :9453-9454 у ремонта), и обработчик приказа сразу ищет следующий
            // сегмент с ТЕМ ЖЕ `bRepair` (miscext.script:343-350). Именно
            // поэтому крестьяне «переползают» вдоль стены. Цепочка РЕМОНТА
            // переходит и на повреждённый сегмент — отступление
            // `repair-chain-damaged-segment` (описка `maxhp < hp`,
            // unit.script:9156, спека §12.5); цепочка стройки, как и в
            // оригинале, берёт только недострой (`wall::next_for_work`).
            let me = crate::world::UnitId {
                index: i as u32,
                generation: w.units[i].generation,
            };
            // Достроил ШАХТУ — сам пошёл внутрь, приказа игрока не надо:
            // `if (not bRepair) and bbuilt` и `usage = gc_obj_usage_mine`
            // (unit.script:9418-9423) даёт `_unit_ClearOrders(goHnd)` +
            // `_unit_OrderGoInside(goHnd, trgHnd)` — ровно тот же путь, что
            // у ручного приказа. У РЕМОНТА этой ветки нет (:9443-9455).
            // `_unit_OrderGoInside` (unit.script:5566-5578) молча ничего не
            // делает, когда мест уже нет, — поэтому очередь чистится ДО
            // попытки, иначе приказ `build` остался бы висеть навсегда.
            if !repair && crate::mine::is_mine(w, target.index as usize) {
                crate::orders::clear_orders(&mut w.units[i]);
                crate::mine::order_go_inside(w, &[me], target, true);
                continue;
            }
            finish_build(w, i, target, repair);
            continue;
        }
        let pos = w.units[i].pos;
        if !working {
            let eps = reach_eps();
            if (goal - pos).len_sq() > eps * eps {
                continue; // идём (движение отработало по goal)
            }
            if w.map.blocked_at(pos) || occupied_by_worker(w, target, goal) {
                if retarget_build(w, i) {
                    rejected.push(i);
                }
                continue;
            }
            // Пришёл: `action_build`, накопитель стартует с полного периода —
            // удар приходит по КОНЦУ цикла анимации.
            w.units[i].order = Order::Build {
                target,
                point,
                goal,
                cooldown: HIT_PERIOD_16,
                working: true,
                repair,
            };
            continue;
        }
        let next = if cooldown > TICK_16 {
            cooldown - TICK_16
        } else {
            hit(w, target, class, repair);
            cooldown + HIT_PERIOD_16 - TICK_16
        };
        w.units[i].order = Order::Build {
            target,
            point,
            goal,
            cooldown: next,
            working: true,
            repair,
        };
    }

    if rejected.len() != approaching {
        rejected.sort_unstable();
    }
    for bi in 0..w.buildings.len() {
        if w.buildings[bi].alive && !w.buildings[bi].built {
            control_build_progress(w, bi);
        }
    }
}

/// Удар молотком (onaclanimationreachedconstruct.inc:23-41). Развилку решает
/// СОСТОЯНИЕ ЦЕЛИ, а не тип приказа:
///
/// * `not bbuilt` — обычный прогресс стройки (`delta =
///   gc_buildtime_progressperhit / buildtime`, `deltahp = round(maxhp·delta)`),
///   и НЕВАЖНО, каким приказом крестьянина сюда привели: приказ `repair` на
///   недострое строит его по `buildtime` (спека §12.8 п.25);
/// * `bbuilt` и приказ `repair` — плоские `gc_gameplay_repairhp = 20` hp
///   (dmscript.global:211), независимо от maxhp и buildtime, БЕСПЛАТНО
///   (вызова `_unit_ApplyCostByID` в этой ветке нет). При периоде удара 137/16
///   тика (0.428125 с, [`HIT_PERIOD_16`]) это ≈ 46.7 hp/с одним крестьянином —
///   замер оригинала 20 hp / 0.429 с ≈ 46.6 hp/с (спека §12.6);
/// * `bbuilt` и приказ `build` — не делает НИЧЕГО (в оригинале обе ветки `if`
///   мимо); у нас такой приказ снимается ещё в [`run`].
fn hit(w: &mut World, target: BuildingId, class: u16, repair: bool) {
    let owner = w.buildings[target.index as usize].owner;
    let bc = &w.building_classes[class as usize];
    let (mut delta, mut deltahp, maxhp) = (bc.hit_progress(), bc.hit_hp(), bc.maxhp);
    // `buildtimeperc` растягивает `objbase.buildtime`, а удар считается
    // `delta := gc_buildtime_progressperhit/objbase.buildtime` и
    // `deltahp := round(maxhp*delta)` (onaclanimationreachedconstruct.inc:
    // 27-34) — значит апгрейд делит и то и другое. Без апгрейда множитель
    // равен единице, и обе величины остаются точными целыми расчётами
    // [`crate::building::BuildingClass::hit_progress`].
    let scale = crate::upgrade::buildtime_scale_of(w, owner, true, class);
    if scale != Fx::ONE && scale > Fx::ZERO {
        delta /= scale;
        deltahp =
            round_ties_even_fx(Fx::from_num(maxhp) * delta).clamp(0, i64::from(i32::MAX)) as i32;
    }
    let b = &mut w.buildings[target.index as usize];
    if b.built {
        if repair {
            b.hp = (b.hp + REPAIR_HP).min(maxhp);
        }
        return;
    }
    b.build_progress += delta;
    if b.hp + deltahp > maxhp {
        deltahp = maxhp - b.hp;
    }
    b.hp += deltahp;
}

/// Delphi `round` для Fx: половина — к чётному (то же правило, что у
/// [`crate::building::BuildingClass::hit_hp`], только не в целых).
fn round_ties_even_fx(x: Fx) -> i64 {
    let floor = x.floor().to_num::<i64>();
    let frac = x - Fx::from_num(floor);
    let half = Fx::ONE / Fx::from_num(2);
    match frac.cmp(&half) {
        std::cmp::Ordering::Less => floor,
        std::cmp::Ordering::Greater => floor + 1,
        std::cmp::Ordering::Equal => floor + (floor & 1),
    }
}

/// `_unit_ControlBuildProgress` (unit.script:6574-6608): прогресс — храповик
/// (максимум из суммы дельт и `hp/maxhp`, не убывает), при `hp >= maxhp`
/// здание переключается в готовое (ontagstates.inc:134-137).
fn control_build_progress(w: &mut World, bi: usize) {
    let bc = &w.building_classes[w.buildings[bi].class as usize];
    let (maxhp, bwall) = (bc.maxhp, bc.is_wall());
    let b = &mut w.buildings[bi];
    // Апгрейженная стена достраивается МГНОВЕННО: `if bwall and
    // (individual.upglevel > 0) then hp := maxhp` (unit.script:6580-6581).
    // Это и есть механизм «ворота не надо строить» — крестьяне им не нужны.
    if bwall && b.upg_level > 0 {
        b.hp = maxhp;
    }
    // maxhp = 0 → newprogress := 1 + ErrorLog (unit.script:6585-6587).
    let newprogress = if maxhp > 0 {
        Fx::from_num(b.hp) / Fx::from_num(maxhp)
    } else {
        Fx::ONE
    };
    if newprogress > b.build_progress {
        b.build_progress = newprogress;
    }
    let completed = if b.hp >= maxhp {
        let first = !b.built;
        b.built = true;
        b.hp = maxhp;
        b.build_progress = Fx::ONE;
        first
    } else {
        if b.build_progress > Fx::ONE {
            b.build_progress = Fx::ONE;
        }
        false
    };
    // Тег «построено» зовёт `_unit_AddObjToPlayerCounters(myHnd, True, …)`
    // (units/building.inc/ontagstates.inc:138) — ровно здесь здание попадает
    // в `produced` и в очки игрока.
    if completed {
        let (owner, class) = (w.buildings[bi].owner, w.buildings[bi].class);
        crate::stats::building_added(w, owner, class, false);
        w.register_building(BuildingId {
            index: bi as u32,
            generation: w.buildings[bi].generation,
        });
        // Ворота на достройке проём НЕ трогают: он занят с рождения объекта
        // (`initial.inc:287`), а переход в `essential_none | visual_none`
        // зовёт `_misc_OpenCloseGates(myHnd, False, True)` (ontagstates.inc:
        // 211-212) — то есть закрывает уже закрытое. Занять его второй раз
        // значило бы удвоить счётчик занятости.
    }
    // Достроенная мельница сеет поле один раз, сама
    // (units/building.inc/ontagstates.inc:140-145: `_unit_OrderProduce(myHnd,
    // cid, fieldid, 1)`, а приказ `field` исполняется в тот же кадр —
    // doprogressorders.inc:129-136).
    if completed && crate::field::is_mill(w, bi) {
        crate::field::seed(w, bi);
    }
}

/// Место под здание с точки зрения [`crate::Command::Construct`] — для
/// превью клиента: полный вердикт (карта, рельеф, соседи, тела юнитов,
/// ресурсы) плюс цена с учётом подорожания.
pub fn can_construct(w: &World, owner: u8, class: u16, pos: V2) -> Result<(), PlaceError> {
    if w.building_classes.get(class as usize).is_none() {
        return Err(PlaceError::BadClass);
    }
    if !crate::access::construct_access(w, owner, class).is_ok() {
        return Err(PlaceError::NoAccess);
    }
    w.check_site_wall(owner, class, pos, &[], &[])?;
    if !w.can_apply_cost(owner, &building_cost(w, owner, class)) {
        return Err(PlaceError::NoResources);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wall_retarget_uses_working_action_epsilon_and_file_order() {
        let mut class = crate::BuildingClass::simple("wall", 1000, crate::Footprint::rect(2, 2));
        class.bwall = true;
        let offset = V2::new(Fx::ZERO, Fx::ONE);
        let left = V2::new(-Fx::ONE / 2, Fx::ONE);
        let right = V2::new(Fx::ONE / 2, Fx::ONE);
        class
            .wall_builder_points
            .insert(1, vec![offset, left, right]);
        let mut w = World::new(1, crate::Map::open(16, 16), crate::scenario::m1_classes())
            .with_building_classes(vec![class]);
        let center = crate::Map::tile_center(6, 6);
        let target = w.place_foundation(0, 0, center).unwrap();
        w.buildings[target.index as usize].variation = 1;
        let occupied = w.spawn(0, 0, center + offset);
        let builder = w.spawn(0, 0, center + offset);
        // Оригинальный GetFreeBuilderPoint проверяет цель действия build
        // независимо от типа приказа, расстояние строго меньше epsilon.
        // (unit.script:8656-8683). Работающая цель чуть смещена от точки 0.
        w.units[occupied.index as usize].order = Order::Build {
            target,
            point: 0,
            goal: center + offset + V2::new(Fx::ONE / 8, Fx::ZERO),
            cooldown: 1,
            working: true,
            repair: true,
        };
        w.units[builder.index as usize].order = Order::Build {
            target,
            point: 0,
            goal: center + offset,
            cooldown: 0,
            working: false,
            repair: false,
        };
        retarget_build(&mut w, builder.index as usize);
        assert!(
            matches!(w.unit(builder).unwrap().order, Order::Build { point: 1, goal, .. } if goal == center + left)
        );
    }

    #[test]
    fn ore_diagonal_excludes_both_angle_limits_even_at_long_range() {
        // Границы окна (44°, 46°) и один шаг Q32.32 внутрь с каждой стороны.
        // dx ≈ 2.33 и 221.19 тайла. На второй дистанции умножение в Fx
        // в release меняло знак у верхней границы, но не у нижней.
        for scale in [1_000, 95_000] {
            let dx = Fx::from_bits(10_000_000 * scale);
            let low = Fx::from_bits(9_656_887 * scale);
            let high = Fx::from_bits(10_355_303 * scale);
            assert!(!diagonal_to_mine(dx, low));
            assert!(diagonal_to_mine(dx, low + Fx::DELTA));
            assert!(diagonal_to_mine(dx, high - Fx::DELTA));
            assert!(!diagonal_to_mine(dx, high));
        }
    }
}
