//! Слой армий ИИ (`sim.army`): свои бойцы — [`Army`] (`TArmy`), чужие —
//! КЛАСТЕРЫ [`Cluster`] (`TArmyInfo`) на скан-сетке. Все военные решения бота
//! принимаются по паре «моя армия ↔ ближайший кластер врага», а не по юнитам
//! (спека `ai-army.md` §1, §3).
//!
//! # Архитектурное решение: кластеры — ПЕРЕСЧЁТ БЕЗ КЭША (вопрос разведки §11.8)
//!
//! В оригинале сетка кластеров `gArmyInfoCells` — ГЛОБАЛ вне сохранения
//! (classes.script:7680), переиспользуемый всеми командами по очереди, а
//! `TEnemyInfo.armyInfos` живёт ровно один пересчёт (4 с). Для лочстепа это
//! безопасно только если сетка ЛИБО в снапшоте, ЛИБО пересчитывается на каждом
//! ИИ-заходе без кэша между заходами. Выбран **пересчёт-без-кэша**
//! ([`enemy_clusters`]): он проще, детерминированнее (чистая функция от
//! `World`) и не раздувает снапшот. Цена — O(юниты + ячейки) на заход ИИ раз в
//! 48 тиков, что дёшево. Кластеры в снапшот НЕ идут; в снапшоте живёт только
//! [`Army`] (свои армии, часть `AiState`).
//!
//! # Зависимость от топологии — несущая
//!
//! `region` ячейки/кластера определяет достижимость: [`dist_to_cluster`]
//! возвращает «бесконечность» для кластера в ДРУГОМ регионе (`ai.script:2116`,
//! `WAI:343-345`). Без [`crate::topology`] бот не отличил бы врага за проливом
//! от врага под носом. Регион берётся из [`crate::topology::Topology`].
//!
//! # Что срезано (долг, разбор — `docs/design/m5-ai-topology.md`)
//!
//! * **Башни** (`usage = tower`) в кластеры не попадают: у нас башня — здание
//!   ([`crate::building::Building`]), а не юнит, и слой сканирует юнитов. На
//!   оценку сухопутной силы это не влияет (башня весит `force = 0`, спека §6.2),
//!   только на `landCount`.
//! * **`towerMap`** (карта опасности башен) не перенесена — вся ветка «уйти
//!   из-под башни» (`_ai_GetArmyDanger`, `_ai_SendToMostSafePosition`) в долге.

use crate::fx::{fx_sqrt, Fx, V2};
use crate::world::World;

/// Сторона ячейки скан-сетки в тайлах — `gc_scangrid_size = 4`
/// (dmscript.global:55-59).
pub const SCAN_CELL_TILES: i32 = 4;

/// «Бесконечно далеко»: кластер в другом регионе (`gc_MaxFloat`, `WAI:343`).
/// Берём заведомо больше любой карты (640 тайлов / 4 = 160 ячеек).
pub fn max_dist() -> Fx {
    Fx::from_num(1_000_000)
}

/// Ячейка скан-сетки точки: `floor(x / 4)` (наши координаты от угла, тогда как
/// `_misc_PosToScanGridIndices` берёт `floor((x + W/2)/4)` от центра — сдвиг уже
/// в самих координатах, ср. `map.rs`).
pub fn scan_cell(x: Fx) -> i32 {
    (x / SCAN_CELL_TILES as i64).floor().to_num::<i32>()
}

/// Дробный индекс ячейки: `x / 4` (`_misc_PosToScanGridPos`, `MSC:1995-1999`) —
/// им меряет расстояние [`dist_to_cluster`].
fn scan_frac(x: Fx) -> Fx {
    x / SCAN_CELL_TILES as i64
}

/// Род войск ячейки/кластера — счётчики `TArmyInfoCell` (classes.script:6138)
/// по `usage` (AIL:838-867). Переносим C3 (конные стрелки, супермортиры,
/// многостволки считаются, спека §3.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rod {
    Infantry,
    Shooters,
    Cavalry,
    Cannons,
    Mortars,
    Mcannons,
    Ships,
    /// В белом списке слоя нет — юнит не считается (здания, шахты, крестьяне
    /// вне боя и т.п.). NB: крестьянин (`peasant`) в слой ВХОДИТ как infantry.
    None,
}

/// Классификация `usage → Rod` (AIL:803-867). `usage` — `gc_obj_usage_*`
/// (dmscript.global:307-338).
pub fn rod_of(usage: i64) -> Rod {
    match usage {
        23 | 20 | 11 => Rod::Infantry, // peasant, lightinfantry, grenadier
        21 | 30 => Rod::Shooters,      // shooter, archer
        8 | 22 | 24 => Rod::Cavalry,   // fasthorse, hardhorse, horseshooter
        10 => Rod::Cannons,            // cannon
        9 | 18 => Rod::Mortars,        // mortar, supermortar
        31 => Rod::Mcannons,           // mcannon
        // корабли: battleship, fisher, frigate, galley, yacht, xebec, transport
        14 | 16 | 25 | 26 | 27 | 28 | 29 => Rod::Ships,
        _ => Rod::None,
    }
}

/// Кластер врага `TArmyInfo` (classes.script:3772-3866): группа ячеек
/// скан-сетки, связная по 8 соседям. Габарит — в ЯЧЕЙКАХ.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cluster {
    pub infantry: u32,
    pub shooters: u32,
    pub cavalry: u32,
    pub cannons: u32,
    pub mortars: u32,
    pub mcannons: u32,
    pub ships: u32,
    /// Сумма `aiforce` (AIL:946).
    pub force: i64,
    /// `infantry+shooters+cavalry+cannons+mortars+mcannons(+towers)` (AIL:952).
    pub land_count: u32,
    /// `= ships` (AIL:953).
    pub water_count: u32,
    /// Габарит в ячейках скан-сетки (`IncludePos`, CLS:3819-3829).
    pub min_x: i32,
    pub max_x: i32,
    pub min_y: i32,
    pub max_y: i32,
    /// `-1` нет, `-2` несколько, иначе один регион (`IncludeRegions`, CLS:3831).
    pub region: i32,
    /// Все регионы кластера без дублей.
    pub regions: Vec<u16>,
}

impl Cluster {
    fn include_pos(&mut self, sx: i32, sy: i32) {
        if self.min_x < 0 {
            self.min_x = sx;
            self.max_x = sx;
            self.min_y = sy;
            self.max_y = sy;
        } else {
            self.min_x = self.min_x.min(sx);
            self.max_x = self.max_x.max(sx);
            self.min_y = self.min_y.min(sy);
            self.max_y = self.max_y.max(sy);
        }
    }

    /// `IncludeRegions` (CLS:3831-3865): конечный автомат по `region`.
    fn include_region(&mut self, cregion: i32) {
        if cregion >= 0 && cregion != self.region {
            match self.region {
                -1 => self.region = cregion,
                -2 => {
                    let r = cregion as u16;
                    if !self.regions.contains(&r) {
                        self.regions.push(r);
                    }
                }
                prev => {
                    // «один → много»: обе роняются в список, дубль возможен —
                    // безвредный баг оригинала (спека §3.5).
                    self.regions.push(prev as u16);
                    self.regions.push(cregion as u16);
                    self.region = -2;
                }
            }
        }
    }
}

/// Одна ячейка сетки на время пересчёта (`TArmyInfoCell`). Живёт только внутри
/// [`enemy_clusters`].
#[derive(Clone, Default)]
struct Cell {
    infantry: u32,
    shooters: u32,
    cavalry: u32,
    cannons: u32,
    mortars: u32,
    mcannons: u32,
    ships: u32,
    force: i64,
    /// Есть ли в ячейке хоть один враг (AIL:835).
    checked: bool,
    /// `-1` пусто, `-2` несколько, иначе номер региона.
    region: i32,
    /// Индекс кластера или `-1`.
    army: i32,
}

/// Построить кластеры ВРАГОВ игрока `bot` (`_ai_CalcEnemyArmies`, AIL:765-962).
/// Пересчёт без кэша: чистая функция от [`World`]. Кластеры нумеруются обходом
/// `x` внешний, `y` внутренний — наблюдаемый порядок (спека §3.6).
pub fn enemy_clusters(w: &mut World, bot: u8) -> Vec<Cluster> {
    // Топологию строим один раз, дальше читаем через &scratch (immutable).
    w.topology();
    let topo = &w.scratch.topology;
    let cols = w.map.width().div_ceil(SCAN_CELL_TILES as u32) as i32;
    let rows = w.map.height().div_ceil(SCAN_CELL_TILES as u32) as i32;
    if cols <= 0 || rows <= 0 {
        return Vec::new();
    }
    let idx = |sx: i32, sy: i32| (sy * cols + sx) as usize;
    let mut grid = vec![Cell::default(); (cols * rows) as usize];
    for c in grid.iter_mut() {
        c.region = -1;
        c.army = -1;
    }

    // ---- Фаза 2: раскладка вражеских юнитов по ячейкам -------------------
    for u in &w.units {
        if !u.is_playable() || !w.player(bot).is_enemy(u.owner) {
            continue;
        }
        let class = &w.classes[u.class as usize];
        let rod = rod_of(class.usage);
        if rod == Rod::None {
            continue;
        }
        let (sx, sy) = (scan_cell(u.pos.x), scan_cell(u.pos.y));
        if sx < 0 || sy < 0 || sx >= cols || sy >= rows {
            continue;
        }
        let cell = &mut grid[idx(sx, sy)];
        match rod {
            Rod::Infantry => cell.infantry += 1,
            Rod::Shooters => cell.shooters += 1,
            Rod::Cavalry => cell.cavalry += 1,
            Rod::Cannons => cell.cannons += 1,
            Rod::Mortars => cell.mortars += 1,
            Rod::Mcannons => cell.mcannons += 1,
            Rod::Ships => cell.ships += 1,
            Rod::None => unreachable!(),
        }
        cell.force += class.aiforce;
        cell.checked = true;
        // Регион юнита сливается в ячейку тем же автоматом, что IncludeRegions,
        // но с очисткой списка при «один → много» (AIL:817-832). Список
        // регионов ячейки нам не нужен, поэтому храним только состояние.
        if let Some(r) = topo.region_at(u.pos) {
            let cr = i32::from(r);
            if cell.region == -1 {
                cell.region = cr;
            } else if cell.region >= 0 && cell.region != cr {
                cell.region = -2;
            }
        }
    }

    // ---- Фаза 3: кластеризация волной, 8-связно (AIL:880-929) ------------
    // Обход x внешний, y внутренний — задаёт нумерацию кластеров.
    let mut clusters: Vec<Cluster> = Vec::new();
    let mut stack: Vec<(i32, i32)> = Vec::new();
    for x0 in 0..cols {
        for y0 in 0..rows {
            let i0 = idx(x0, y0);
            if !grid[i0].checked || grid[i0].army >= 0 {
                continue;
            }
            let ci = clusters.len() as i32;
            let mut cl = Cluster {
                min_x: -1,
                region: -1,
                ..Default::default()
            };
            grid[i0].army = ci;
            stack.push((x0, y0));
            while let Some((cx, cy)) = stack.pop() {
                let ii = idx(cx, cy);
                accumulate(&mut cl, &grid[ii]);
                cl.include_pos(cx, cy);
                cl.include_region(grid[ii].region);
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let (nx, ny) = (cx + dx, cy + dy);
                        if nx < 0 || ny < 0 || nx >= cols || ny >= rows {
                            continue;
                        }
                        let ni = idx(nx, ny);
                        if grid[ni].checked && grid[ni].army < 0 {
                            grid[ni].army = ci;
                            stack.push((nx, ny));
                        }
                    }
                }
            }
            // Фаза 5: производные (AIL:949-960).
            cl.land_count =
                cl.infantry + cl.shooters + cl.cavalry + cl.cannons + cl.mortars + cl.mcannons;
            cl.water_count = cl.ships;
            // Добор: единственный регион дополнительно кладётся в regions
            // (AIL:958-959), чтобы `regions` всегда содержал все регионы.
            if cl.region >= 0 && !cl.regions.contains(&(cl.region as u16)) {
                cl.regions.push(cl.region as u16);
            }
            clusters.push(cl);
        }
    }
    clusters
}

fn accumulate(cl: &mut Cluster, cell: &Cell) {
    cl.infantry += cell.infantry;
    cl.shooters += cell.shooters;
    cl.cavalry += cell.cavalry;
    cl.cannons += cell.cannons;
    cl.mortars += cell.mortars;
    cl.mcannons += cell.mcannons;
    cl.ships += cell.ships;
    cl.force += cell.force;
}

/// `maxArmyForce` — сильнейший кластер (AIL:950).
pub fn max_army_force(clusters: &[Cluster]) -> i64 {
    clusters.iter().map(|c| c.force).max().unwrap_or(0)
}

/// `_ai_GetDistanceToArmy` (WAI:340-391): расстояние В ЯЧЕЙКАХ от точки до
/// прямоугольника кластера. `army_region < 0` или кластер в другом регионе →
/// [`max_dist`]. Читаем «ловушку приоритета» буквально (`and` крепче `or`,
/// WAI:345): недостижимо, если `army_region` не определился.
pub fn dist_to_cluster(pos: V2, army_region: i32, cluster: &Cluster) -> Fx {
    let in_region = army_region >= 0 && cluster.region == army_region;
    let in_regions =
        army_region >= 0 && cluster.regions.iter().any(|&r| i32::from(r) == army_region);
    if !(in_region || in_regions) {
        return max_dist();
    }
    let sx = scan_frac(pos.x);
    let sy = scan_frac(pos.y);
    let min_x = Fx::from_num(cluster.min_x);
    let max_x = Fx::from_num(cluster.max_x);
    let min_y = Fx::from_num(cluster.min_y);
    let max_y = Fx::from_num(cluster.max_y);
    // xVal/yVal: -1 (левее/ниже), 0 (внутри полосы), 1 (правее/выше).
    let xval = if sx <= min_x {
        -1
    } else if sx < max_x {
        0
    } else {
        1
    };
    let yval = if sy <= min_y {
        -1
    } else if sy < max_y {
        0
    } else {
        1
    };
    let euclid = |ax: Fx, ay: Fx| fx_sqrt((sx - ax) * (sx - ax) + (sy - ay) * (sy - ay));
    match (xval, yval) {
        (0, 0) => Fx::ZERO,
        (0, -1) => min_y - sy,
        (0, 1) => sy - max_y,
        (-1, 0) => min_x - sx,
        (1, 0) => sx - max_x,
        (-1, -1) => euclid(min_x, min_y),
        (-1, 1) => euclid(min_x, max_y),
        (1, -1) => euclid(max_x, min_y),
        (1, 1) => euclid(max_x, max_y),
        _ => unreachable!(),
    }
}

/// Ближайший к точке кластер С СУШЕЙ, достижимый из `army_region`. Возвращает
/// индекс и расстояние в ячейках. При равенстве побеждает МЕНЬШИЙ индекс
/// (обход от 0 вверх, `WAI:1639`).
pub fn nearest_land_cluster(
    pos: V2,
    army_region: i32,
    clusters: &[Cluster],
) -> Option<(usize, Fx)> {
    let mut best: Option<(usize, Fx)> = None;
    for (i, c) in clusters.iter().enumerate() {
        if c.land_count == 0 {
            continue;
        }
        let d = dist_to_cluster(pos, army_region, c);
        if d >= max_dist() {
            continue;
        }
        if best.is_none_or(|(_, bd)| d < bd) {
            best = Some((i, d));
        }
    }
    best
}

/// `gc_ai_ArmyBattleDist = 4` — «враг уже рядом, пора драться»: расстояние В
/// ЯЧЕЙКАХ скан-сетки (`dmscript.global:477`).
pub const ARMY_BATTLE_DIST: i32 = 4;

/// `gc_ai_GreArmyBattleDist = 2` — то же для ГРЕНАДЁРСКОЙ армии
/// (`dmscript.global:476`): гренадёру нужно подойти вдвое ближе.
pub const GRE_ARMY_BATTLE_DIST: i32 = 2;

/// `_ai_CheckArmyBitva(pArmy, checkArt, enX, enZ)` (`WAI:395-466`) — «есть ли
/// рядом враг, ради которого стоит развернуться в бой».
///
/// Возвращает [`cluster_center`] БЛИЖАЙШЕГО подходящего кластера, если он
/// ближе `bat_dist` ячеек, иначе [`None`]. Это и есть та самая «вражеская
/// точка», к которой оригинал подводит армию в режиме атаки: зоны топологии
/// здесь нет вовсе — `_misc_GetArmyInfoPosition` (`WAI:459`) отдаёт центр
/// габарита кластера, ровно наш [`cluster_center`].
///
/// * `is_art` — в армии есть артиллерийский отряд (`_ai_SquadIsArtillery`,
///   `AIL:2177-2186`); снимает фильтр по составу кластера (`WAI:436`);
/// * `art_only` — В АРМИИ ТОЛЬКО артиллерия (`WAI:408-419`): такая армия в бой
///   не разворачивается вовсе;
/// * `check_art` — `checkArt` (`WAI:437`): считать ли пушки/мортиры кластера
///   поводом для драки. Единственный наш вызов (`WAI:4114`) передаёт `true`.
///
/// # Сводить с [`nearest_land_cluster`] НЕЛЬЗЯ
///
/// Обе функции перебирают ОДИН и тот же список `armyInfos` и выглядят
/// дублем. Они им не являются: у них РАЗНАЯ развязка ничьих, и это
/// наблюдаемо глазом — от неё зависит точка приказа армии:
///
/// * здесь (`_ai_CheckArmyBitva`) обход `downto` (`WAI:432`) при строгом
///   `dist < minDist` (`WAI:445`) — при РАВНОМ расстоянии побеждает
///   кластер со СТАРШИМ индексом;
/// * у [`nearest_land_cluster`] (`_ai_FindNearestArmyInfo`) обход `0 to`
///   (`WAI:1639`) — побеждает МЛАДШИЙ.
///
/// Общий перебор на двоих молча поменяет поведение одной из них.
/// Сторож — тест `equal_distance_goes_to_the_last_cluster`.
///
/// **Расхождение**: оригинал меряет расстояние от `fCurX/fCurZ` КАЖДОГО
/// отряда и берёт минимум (`WAI:439-450`), у нас точка одна — центр армии.
/// Пока `form_one_army` собирает армию из одного элемента, это то же самое.
pub fn check_army_bitva(
    pos: V2,
    army_region: i32,
    is_art: bool,
    art_only: bool,
    check_art: bool,
    bat_dist: Fx,
    clusters: &[Cluster],
) -> Option<V2> {
    // `if not artOnly then` (`WAI:419`) — армия из одних пушек не дерётся.
    if art_only {
        return None;
    }
    let mut best: Option<(usize, Fx)> = None;
    for (i, c) in clusters.iter().enumerate().rev() {
        // Состав кластера (`WAI:436-437`).
        let worth = is_art
            || c.infantry > 0
            || c.shooters > 0
            || c.cavalry > 0
            || (check_art && (c.cannons > 0 || c.mortars > 0 || c.mcannons > 0));
        if !worth {
            continue;
        }
        let d = dist_to_cluster(pos, army_region, c);
        // `if (dist >= 0) and (dist < minDist)` (`WAI:445`): недостижимый
        // кластер отдаёт `gc_MaxFloat` и стартовый `minDist` не побеждает.
        if d >= max_dist() {
            continue;
        }
        if best.is_none_or(|(_, bd)| d < bd) {
            best = Some((i, d));
        }
    }
    // `if (minDist < batDist) and (enInd >= 0)` (`WAI:454`).
    let (ci, d) = best?;
    if d < bat_dist {
        Some(cluster_center(&clusters[ci]))
    } else {
        None
    }
}

/// Центр габарита кластера в МИРОВЫХ координатах (`_misc_GetArmyInfoPosition`,
/// MSC:5471-5484): центр в дробных индексах сетки → мир.
pub fn cluster_center(cluster: &Cluster) -> V2 {
    let cx = Fx::from_num(cluster.min_x + cluster.max_x + 1) / 2;
    let cy = Fx::from_num(cluster.min_y + cluster.max_y + 1) / 2;
    V2::new(cx * SCAN_CELL_TILES as i64, cy * SCAN_CELL_TILES as i64)
}

// ---- слияние армий (`_ai_ArmyJoin`, кирпич N-K59) ------------------------

/// `gc_ai_MergeArmyDist = 3` (`dmscript.global:466`) — на столько СВЯЗЕЙ зон
/// армии должны сойтись, чтобы слиться.
pub const MERGE_ARMY_DIST: i32 = 3;

/// `gc_ai_CityDangerDist = 20` (`dmscript.global:479`) — ближе этого к городу
/// вражеский кластер считается угрозой, и подтяжка отменяется.
pub const CITY_DANGER_DIST: i32 = 20;

/// `gc_ai_MergeArmyCityDist = 25` (`dmscript.global:480`) — КОЛЬЦО у города:
/// подтягивается только армия, слившаяся внутри него.
pub const MERGE_ARMY_CITY_DIST: i32 = 25;

/// `gc_ai_MergeApproachDist = 10` (`dmscript.global:481`) — на столько тайлов
/// слитая армия сдвигается в сторону врага.
pub const MERGE_APPROACH_DIST: i32 = 10;

/// `gc_epsilon = 0.001` (`dmscript.global:814`).
pub fn epsilon() -> Fx {
    Fx::from_num(1) / 1000
}

/// Подтяжка слитой армии к врагу — блок `WAI:2131-2182` внутри
/// `_ai_ArmyJoin`.
///
/// `pos` — центр слияния ([`weighted_center`] отрядов), `city` — «мой город»
/// (`aiData.centerX/centerZ`, центроид крестьян первого захода). Возвращает
/// [`Some`] со СДВИНУТОЙ точкой и [`None`], когда сдвига нет.
///
/// ```text
/// cenDist = |pos − city|
/// если не IsInRange(cenDist, gc_epsilon, 25) — сдвига нет      WAI:2137
/// cenDir = pos − city                                          WAI:2139-2140
/// для кластеров С КОНЦА (downto):                              WAI:2146
///    landCount > 0                                             WAI:2149
///    dist(город, кластер) * 4 < 20  → danger, BREAK             WAI:2151-2156
///    enDir = центр кластера − город                            WAI:2158-2164
///    |enDir| > eps и angle(cenDir, enDir) < minAngle → запомнить WAI:2166-2175
/// если не danger и кластер найден:
///    pos := pos + 10 * normalize(en − pos)                      WAI:2181
/// ```
///
/// # «Минимальный угол» — БЕЗ тригонометрии
///
/// `VectorAngle` — движковый БЕЗЗНАКОВЫЙ угол в ГРАДУСАХ `[0, 180]`. Обе
/// буквы проверены по скриптам: знак `_misc_VectorAngle` приделывает отдельно
/// через `VectorCross` (`misc.script:5700-5708`) — значит сам `VectorAngle`
/// знака не даёт; а `squad.script:335-336` сравнивает его результат с `90` —
/// значит градусы.
///
/// На `[0, 180]` угол СТРОГО убывает по косинусу, поэтому
/// `angle(u, a) < angle(u, b)` ⟺ `cos(u,a) > cos(u,b)` ⟺
/// `dot(u,a)/|a| > dot(u,b)/|b|` (общий множитель `1/|u|` сокращается).
/// Тригонометрия не нужна вовсе: сравниваем `dot(cenDir, enDir) / |enDir|`.
/// Это важно и после N-K80 (`sin_deg`/`cos_deg` считают весь круг): угол здесь
/// потребовал бы ОБРАТНОЙ функции, `atan2` в фиксированной точке, а её у нас
/// нет и не нужно.
///
/// # `downto` (`WAI:2146`)
///
/// Обход С КОНЦА при строгом `angle < minAngle` (`WAI:2169`): при РАВНЫХ
/// углах побеждает кластер со СТАРШИМ индексом. Как в [`check_army_bitva`] и
/// в отличие от [`nearest_land_cluster`].
///
/// Ещё одна буквальность: `break` по опасности (`WAI:2155`) рвёт цикл
/// ЦЕЛИКОМ, поэтому кластеры со старшими индексами, попавшиеся до опасного,
/// уже ничего не решают — результат всё равно отбрасывается (`WAI:2180`).
pub fn merge_approach(city: V2, city_region: i32, pos: V2, clusters: &[Cluster]) -> Option<V2> {
    // `IsInRange(cenDist, gc_epsilon, gc_ai_MergeArmyCityDist)` (`WAI:2137`) —
    // границы включительные, как у `IsInRangeInt` во всех соседних местах.
    let cen_dist = (pos - city).len();
    if cen_dist < epsilon() || cen_dist > Fx::from_num(MERGE_ARMY_CITY_DIST) {
        return None;
    }
    let cen_dir = pos - city;
    let mut danger = false;
    // `minAngle := gc_MaxInt` (`WAI:2141`) — любой угол из `[0, 180]` меньше,
    // поэтому первый подходящий кластер побеждает безусловно.
    let mut best: Option<(V2, Fx)> = None;
    for c in clusters.iter().rev() {
        if c.land_count == 0 {
            continue;
        }
        // `dist * gc_scangrid_size < gc_ai_CityDangerDist` (`WAI:2152`):
        // расстояние В ЯЧЕЙКАХ переводится в тайлы.
        let d = dist_to_cluster(city, city_region, c);
        if d * (SCAN_CELL_TILES as i64) < Fx::from_num(CITY_DANGER_DIST) {
            danger = true;
            break;
        }
        // `_misc_ScanGridIndicesToPos((minX+maxX)/2, (minY+maxY)/2)`
        // (`WAI:2158-2161`) — это ровно `_misc_GetArmyInfoPosition`
        // (`MSC:5471-5484`), то есть наш [`cluster_center`].
        let en = cluster_center(c);
        let en_dir = en - city;
        let len = en_dir.len();
        if len <= epsilon() {
            continue;
        }
        let cos_like = (cen_dir.x * en_dir.x + cen_dir.y * en_dir.y) / len;
        if best.is_none_or(|(_, b)| cos_like > b) {
            best = Some((en, cos_like));
        }
    }
    // `if (not danger) and (enInd >= 0)` (`WAI:2180`).
    if danger {
        return None;
    }
    let (en, _) = best?;
    // `_misc_VectorLerpDist(pos, en, 10)` = `pos + 10 * normalize(en − pos)`
    // (`misc.script:502-510`). Нулевой вектор оригинал нормирует движком; у
    // нас точка совпадения оставляется как есть — сдвигать некуда.
    let dir = en - pos;
    if dir == V2::ZERO {
        return Some(pos);
    }
    Some(pos + dir.norm().scale(Fx::from_num(MERGE_APPROACH_DIST)))
}

// ---- решётка отрядов армии (`_ai_SetSquadListPosition`, `AIL:623-693`) ----

/// `gc_ai_army_offsetcol` = `gc_ai_army_offsetrow` = 6 тайлов
/// (`dmscript.global:600-601`; в `TArmy` они лежат полями `fOffsetCol`/
/// `fOffsetRow`, `classes.script:1209-1210`).
pub const ARMY_OFFSET: i32 = 6;

/// Шаг выборки трассы — как у [`crate::guard`]: половина полуклетки.
fn trace_step() -> Fx {
    Fx::ONE / 4
}

/// Потолок выборок одной трассы: 6 тайлов диагонали решётки с запасом.
const TRACE_MAX_STEPS: i32 = 256;

/// `VectorRotateY(dir, 90)` (`AIL:656`) — поворот НА ПРЯМОЙ УГОЛ, поэтому
/// тригонометрия не нужна вовсе: это перестановка координат со знаком.
/// Тригонометрия полного круга, которой у ядра нет (разбор — кирпич N-K75),
/// здесь ни при чём.
///
/// Знак берётся НЕ из общих соображений, а из уже перенесённого вызова ТОЙ ЖЕ
/// движковой функции с противоположным аргументом: `WriteMove` делает
/// `VectorRotateY(hdir, -90)` (`writemove.inc:27`), и у нас это
/// `(dir.y, −dir.x)` (`world/issue.rs`, сетка сборной группы). Значит `+90` —
/// обратное преобразование, `(−dir.y, dir.x)`.
///
/// (Таблица [`crate::rotate::dir_from_roll`] сюда не годится: там СВОЯ
/// система знаков — угол КРЕНА модели, а не аргумент `VectorRotateY`.)
pub fn hdir(dir: V2) -> V2 {
    V2::new(-dir.y, dir.x)
}

/// Целочисленный `MathCeil(Sqrt(n))` (`AIL:626`).
fn isqrt_ceil(n: usize) -> usize {
    let mut c = 0usize;
    while c * c < n {
        c += 1;
    }
    c
}

/// Точки решётки для `n` ЭЛЕМЕНТОВ армии вокруг `pos` (`AIL:626-669`).
///
/// ```text
/// aCols = ceil(sqrt(n));  aRows = ceil(n / aCols)          AIL:626-627
/// hdir  = dir, повёрнутый на +90°                          AIL:656
/// col = i mod aCols;  row = i div aCols                    AIL:663-664
/// offDir  = ((aRows-1)/2 - row) * 6                        AIL:665
/// offHDir = ((aCols-1)/2 - col) * 6                        AIL:666
/// x = pos + offHDir*hdir + offDir*dir                      AIL:668-669
/// ```
///
/// Деления `(aRows-1)/2` и `n/aCols` у оригинала ВЕЩЕСТВЕННЫЕ (в Delphi `/` —
/// не целочисленное деление), поэтому при чётном числе строк центр решётки
/// приходится на полушаг; у нас это `Fx`, а не `usize`.
///
/// `dir` обязан быть единичным — нормирует вызывающий (`AIL:651`).
pub fn grid_slots(n: usize, pos: V2, dir: V2) -> Vec<V2> {
    if n == 0 {
        return Vec::new();
    }
    let cols = isqrt_ceil(n).max(1);
    let rows = n.div_ceil(cols);
    let h = hdir(dir);
    let step = Fx::from_num(ARMY_OFFSET);
    let half_rows = (Fx::from_num(rows as i64) - Fx::ONE) / 2;
    let half_cols = (Fx::from_num(cols as i64) - Fx::ONE) / 2;
    (0..n)
        .map(|i| {
            let col = Fx::from_num((i % cols) as i64);
            let row = Fx::from_num((i / cols) as i64);
            let off_dir = (half_rows - row) * step;
            let off_hdir = (half_cols - col) * step;
            pos + h.scale(off_hdir) + dir.scale(off_dir)
        })
        .collect()
}

/// `TraceLineQuadTree(pos → slot)` (`AIL:677-681`): не прошло — элемент
/// ставится РОВНО в `pos`.
///
/// Тела у движковой функции в скриптах нет, поэтому берём ту же замену, что
/// уже принята для `TraceLineQuadTreeExt` в [`crate::guard`]: выборка луча
/// шагом [`trace_step`]. Приоритет `TopologyGetTopologyPriority` (`AIL:676`)
/// у нас выражен самим слоем занятости: `Map::blocked_at` — это «стена или
/// здание», то есть то, что режет топологию.
pub fn traced_slot(map: &crate::map::Map, pos: V2, slot: V2) -> V2 {
    let delta = slot - pos;
    let dist = delta.len();
    if dist == Fx::ZERO {
        return slot;
    }
    let dir = delta.norm();
    let step = trace_step();
    let mut k = 1;
    while k <= TRACE_MAX_STEPS {
        let t = step * Fx::from_num(k);
        if t >= dist {
            break;
        }
        if map.blocked_at(pos + dir.scale(t)) {
            return pos;
        }
        k += 1;
    }
    if map.blocked_at(slot) {
        pos
    } else {
        slot
    }
}

/// Взвешенный по ЧИСЛУ ЮНИТОВ центр расставленных элементов
/// (`AIL:671-673`, `AIL:688-692`).
///
/// В оригинале он определяет новую `fTopZone` армии (`AIL:719-723`); поля
/// `fTopZone` у нашей [`crate::ai::Army`] пока нет — долг, названный в
/// `docs/design/nk46-army-grid.md`. Здесь центр нужен сам по себе: по нему
/// берётся `dir`, когда его не задали.
pub fn weighted_center(slots: &[(V2, i64)]) -> Option<V2> {
    let total: i64 = slots.iter().map(|(_, w)| *w).sum();
    if total <= 0 {
        return None;
    }
    let mut acc = V2::ZERO;
    for (p, w) in slots {
        acc = acc + p.scale(Fx::from_num(*w));
    }
    Some(acc.scale(Fx::ONE / Fx::from_num(total)))
}

// ---- карта опасности от вражеских башен (`towerMap`, кирпич N-K48) -------

/// `gc_ai_SafePositionDist = 3` (`G:469`) — дальше этого по СВЯЗЯМ зон
/// безопасную позицию не ищут.
pub const SAFE_POSITION_DIST: u8 = 3;

/// Сдвиг диагональных проб опасности: ±2 ячейки скан-сетки
/// (`WAI:1969-1979`).
const DANGER_DIAG: i32 = 2;

/// Порог ДВА (`WAI:2638`, `:2679`) — «идти НЕ СТОИТ»: он стои́т там, где армия
/// собирается КУДА-ТО ДВИНУТЬСЯ (нет пути; целевая зона опасна).
pub const DANGER_RETREAT: i32 = 2;

/// Порог ОДИН (`WAI:2664`) — «СТОЯТЬ здесь нельзя»: опасность собственной
/// позиции армии.
///
/// Пороги разные не по недосмотру: «я уже стою под огнём» — решение более
/// срочное, чем «шаг ведёт в опасное место», поэтому и срабатывает раньше.
/// Практическая разница видна на одной башне: `500 / attPause` от одной башни
/// с паузой 3 с даёт ≈167, оба порога перекрыты, — но на дальней диагонали
/// пробы (`WAI:1969-1979`) числа складываются иначе, и порог 1 ловит то, что
/// порог 2 пропускает.
pub const DANGER_STAND: i32 = 1;

/// Опасность ОДНОЙ ячейки скан-сетки от вражеских башен — `towerMap[gx, gz]`
/// оригинала (`_unit_ProcessTower`, `unit.script:3368-3487`).
///
/// ```text
/// радиус в ячейках: weapon[0].radiusMax / gc_scangrid_size (4)  unit.script:3394
/// вклад башни:      curDan = 5 * 100 / attPause                 unit.script:3415
/// attPause = weapon[0].pause * individual.attackRate            unit.script:3383-3385
/// накрытие:         (i-gx)² + (j-gz)² <= maxRad²                unit.script:3427
/// ```
///
/// **У нас это ПРОИЗВОДНАЯ, а не состояние.** Оригинал держит `towerMap` в
/// `TEnemyInfo` и правит её дельтами — четыре режима `+cur`, `+cur−old`,
/// `−old`, `−cur` (`unit.script:3430-3474`) — ровно затем, чтобы не считать
/// заново; при смене списка башен карта обнуляется целиком (`AIL:974-976`),
/// то есть она чистая функция текущих вражеских башен. Мы её и считаем на
/// месте: сумма по башням даёт ТЕ ЖЕ числа, а в снапшот и state-hash ничего
/// не добавляется.
///
/// `attPause` оригинала — в СЕКУНДАХ, у нас пауза оружия в ТИКАХ
/// ([`crate::class::WeaponClass::pause_ticks`], 20 тиков в секунде), поэтому
/// `500 / (ticks / 20)`. Масштаб важен: гейты сравнивают опасность с 1 и 2
/// (`WAI:2638`, `:2664`, `:2679`).
pub fn tower_danger_at_cell(w: &World, bot: u8, gx: i32, gz: i32) -> Fx {
    let mut sum = Fx::ZERO;
    for b in &w.buildings {
        if !b.alive || !b.built || !w.is_enemy(bot, b.owner) {
            continue;
        }
        let bc = &w.building_classes[b.class as usize];
        if bc.usage != crate::zones::USAGE_TOWER {
            continue;
        }
        let Some(wp) = bc.weapon.as_ref() else {
            continue;
        };
        if wp.pause_ticks == 0 {
            continue;
        }
        // `attPause * individual.attackRate` (`unit.script:3385`): множитель
        // паузы, который двигают апгрейды башни (кирпич N-K54).
        let pause_ticks = Fx::from_num(wp.pause_ticks) * b.attack_rate;
        if pause_ticks <= Fx::ZERO {
            continue;
        }
        let pause_sec = pause_ticks / Fx::from_num(crate::TICK_RATE);
        // Радиус в ЯЧЕЙКАХ, как в оригинале (`unit.script:3394`): деление
        // ЦЕЛОЕ по смыслу сравнения `<= Sqr(maxRad)` — держим в Fx.
        let rad_cells = wp.range_max / Fx::from_num(SCAN_CELL_TILES);
        let (bx, bz) = (scan_cell(b.pos().x), scan_cell(b.pos().y));
        let (dx, dz) = (Fx::from_num(gx - bx), Fx::from_num(gz - bz));
        if dx * dx + dz * dz > rad_cells * rad_cells {
            continue;
        }
        sum += Fx::from_num(500) / pause_sec;
    }
    sum
}

/// `_ai_GetArmyDanger(pArmy, posX, posZ, dirX, dirZ)` (`WAI:1906-1986`) —
/// МАКСИМУМ опасности по всем элементам армии, поставленным в решётку вокруг
/// `pos`.
///
/// Решётка — та же, что у марша ([`grid_slots`], [`traced_slot`], кирпич
/// N-K46): `ceil(sqrt(N))` столбцов, шаг 6 тайлов, срез трассировкой. На
/// каждый элемент берутся ПЯТЬ ячеек скан-сетки: своя и четыре диагонали со
/// сдвигом ±2 (`WAI:1963-1979`), из них максимум.
///
/// `dir` оригинал берёт нулевым и выводит как `normalize(pos − fCurX/fCurZ)`,
/// иначе `(1, 0)` (`WAI:1920-1929`); `army_center` — наша замена кэшу
/// `fCur*` (то же расхождение, что названо в `nk46-army-grid.md` §3).
pub fn army_danger(w: &World, bot: u8, elements: usize, army_center: V2, pos: V2) -> Fx {
    if elements == 0 {
        return Fx::ZERO;
    }
    let march = pos - army_center;
    let dir = if march == V2::ZERO {
        V2::new(Fx::ONE, Fx::ZERO)
    } else {
        march.norm()
    };
    let mut max = Fx::ZERO;
    for slot in grid_slots(elements, pos, dir) {
        let p = traced_slot(&w.map, pos, slot);
        let (gx, gz) = (scan_cell(p.x), scan_cell(p.y));
        for (ox, oz) in [
            (0, 0),
            (-DANGER_DIAG, -DANGER_DIAG),
            (-DANGER_DIAG, DANGER_DIAG),
            (DANGER_DIAG, -DANGER_DIAG),
            (DANGER_DIAG, DANGER_DIAG),
        ] {
            let (cx, cz) = (gx + ox, gz + oz);
            if cx < 0 || cz < 0 {
                continue;
            }
            let d = tower_danger_at_cell(w, bot, cx, cz);
            if d > max {
                max = d;
            }
        }
    }
    max
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::class::UnitClass;
    use crate::map::Map;

    // ---- решётка отрядов (кирпич N-K46) ---------------------------------

    fn v(x: i64, y: i64) -> V2 {
        V2::new(Fx::from_num(x), Fx::from_num(y))
    }

    // ---- N-K59: подтяжка слитой армии к врагу (`WAI:2131-2182`) ----------

    /// Кластер с сушей в регионе 0 по габариту В ЯЧЕЙКАХ.
    fn land_cluster(min_x: i32, max_x: i32, min_y: i32, max_y: i32) -> Cluster {
        Cluster {
            infantry: 1,
            land_count: 1,
            min_x,
            max_x,
            min_y,
            max_y,
            region: 0,
            ..Default::default()
        }
    }

    /// Сцена подтяжки: город (100,100), кластер справа-выше и симметричный
    /// ему справа-ниже — оба ДАЛЬШЕ `gc_ai_CityDangerDist`.
    fn city() -> V2 {
        at(100, 100)
    }

    /// КОЛЬЦО `IsInRange(cenDist, gc_epsilon, 25)` (`WAI:2137`): вне кольца
    /// подтяжки нет ни при каком враге.
    #[test]
    fn the_merge_pull_works_only_inside_the_city_ring() {
        let cl = [land_cluster(40, 40, 25, 25)];
        // Ровно в городе — `cenDist < gc_epsilon`, вектор направления вырожден.
        assert_eq!(
            merge_approach(city(), 0, city(), &cl),
            None,
            "центр слияния совпал с городом — подтягивать не от чего"
        );
        // За кольцом (26 тайлов) — тоже нет.
        assert_eq!(
            merge_approach(city(), 0, at(126, 100), &cl),
            None,
            "26 тайлов — уже вне кольца 25"
        );
        // На самой границе кольца — есть (границы включительные).
        assert!(
            merge_approach(city(), 0, at(125, 100), &cl).is_some(),
            "ровно 25 тайлов — ещё в кольце"
        );
    }

    /// Сдвиг — РОВНО `gc_ai_MergeApproachDist = 10` тайлов и именно В СТОРОНУ
    /// выбранного кластера (`_misc_VectorLerpDist`, `misc.script:502-510`).
    #[test]
    fn the_merge_pull_is_exactly_ten_tiles_toward_the_enemy() {
        let cl = [land_cluster(40, 40, 25, 25)];
        let pos = at(110, 100);
        let got = merge_approach(city(), 0, pos, &cl).expect("подтяжка есть");
        let step = got - pos;
        let ten = Fx::from_num(10);
        assert!(
            (step.len() - ten).abs() < Fx::from_num(1) / 1000,
            "сдвиг ровно на 10 тайлов, а не {step:?}"
        );
        let want = (cluster_center(&cl[0]) - pos).norm();
        assert!(
            (step.norm() - want).len() < Fx::from_num(1) / 1000,
            "и точно в сторону кластера"
        );
    }

    /// МИНИМАЛЬНЫЙ УГОЛ (`WAI:2168-2175`) — без тригонометрии: побеждает
    /// кластер, чей вектор «город → кластер» ближе к вектору «город → армия».
    #[test]
    fn the_merge_pull_picks_the_smallest_angle() {
        // Армия строго правее города: cenDir = (+10, 0).
        let pos = at(110, 100);
        // [0] почти на одной линии с cenDir, [1] — почти перпендикулярно.
        let cl = [land_cluster(40, 40, 25, 25), land_cluster(25, 25, 40, 40)];
        let got = merge_approach(city(), 0, pos, &cl).expect("подтяжка есть");
        let want = cluster_center(&cl[0]);
        assert!(
            ((got - pos).norm() - (want - pos).norm()).len() < Fx::from_num(1) / 1000,
            "выбран кластер с МЕНЬШИМ углом, а не первый попавшийся"
        );
    }

    /// `downto` (`WAI:2146`) + строгое `angle < minAngle` (`WAI:2169`): при
    /// РАВНЫХ углах побеждает СТАРШИЙ индекс. Мутант «обход от нуля вверх»
    /// краснит тест.
    #[test]
    fn equal_angles_go_to_the_last_cluster() {
        let pos = at(110, 100);
        // Оба ровно симметричны относительно cenDir = (+10, 0):
        // центры (162, 102) и (162, 98).
        let cl = [land_cluster(40, 40, 25, 25), land_cluster(40, 40, 24, 24)];
        let a = cluster_center(&cl[0]);
        let b = cluster_center(&cl[1]);
        assert_eq!(
            (a - city()).len(),
            (b - city()).len(),
            "сцена: углы равны по симметрии"
        );
        let got = merge_approach(city(), 0, pos, &cl).expect("подтяжка есть");
        assert!(
            ((got - pos).norm() - (b - pos).norm()).len() < Fx::from_num(1) / 1000,
            "при равенстве побеждает СТАРШИЙ индекс"
        );
    }

    /// ОТМЕНА (`WAI:2152-2156`): кластер ближе `gc_ai_CityDangerDist = 20`
    /// тайлов к городу ставит `danger` и РВЁТ цикл — подтяжки нет, даже если
    /// хороший кластер уже был найден. Мутант `continue` вместо `break` не
    /// спасёт: результат отбрасывается на `WAI:2180`.
    #[test]
    fn an_enemy_near_the_city_cancels_the_merge_pull() {
        let pos = at(110, 100);
        // [0] — вплотную к городу (1 ячейка = 4 тайла < 20), [1] — далёкий и
        // «правильный». Обход с конца увидит сперва [1], потом сорвётся на [0].
        let cl = [land_cluster(26, 26, 25, 25), land_cluster(40, 40, 25, 25)];
        assert!(
            dist_to_cluster(city(), 0, &cl[0]) * (SCAN_CELL_TILES as i64)
                < Fx::from_num(CITY_DANGER_DIST),
            "сцена: первый кластер угрожает городу"
        );
        assert_eq!(
            merge_approach(city(), 0, pos, &cl),
            None,
            "город не оголяется: армия остаётся в центре слияния"
        );
    }

    /// Кластер без суши в подтяжке не участвует (`landCount > 0`,
    /// `WAI:2149`) — и опасности от него тоже нет.
    #[test]
    fn a_water_only_cluster_is_invisible_to_the_merge_pull() {
        let mut ships = land_cluster(26, 26, 25, 25);
        ships.infantry = 0;
        ships.land_count = 0;
        ships.ships = 1;
        let cl = [ships];
        assert_eq!(
            merge_approach(city(), 0, at(110, 100), &cl),
            None,
            "тянуть не к кому"
        );
        // ... но и `danger` он не поднял: с сухопутным соседом подтяжка есть.
        let cl2 = [cl[0].clone(), land_cluster(40, 40, 25, 25)];
        assert!(
            merge_approach(city(), 0, at(110, 100), &cl2).is_some(),
            "флот у города угрозой по этой ветке НЕ считается"
        );
    }

    // ---- карта опасности от башен (кирпич N-K48) -------------------------

    /// Точка по целым тайлам.
    fn at(x: i64, z: i64) -> V2 {
        V2::new(Fx::from_num(x), Fx::from_num(z))
    }

    /// Мир с ВРАЖЕСКОЙ башней: класс-башня с оружием (пауза 20 тиков = 1 с,
    /// дальность 8 тайлов = 2 ячейки скан-сетки).
    fn tower_world() -> crate::world::World {
        let mut bc = crate::building::BuildingClass::simple(
            "eurtow",
            1000,
            crate::building::Footprint::rect(2, 2),
        );
        bc.usage = crate::zones::USAGE_TOWER;
        bc.price = [0; crate::class::NUM_RESOURCES];
        bc.weapon = Some(crate::class::WeaponClass {
            damage: 10,
            pause_ticks: 20,
            range_max: Fx::from_num(8),
            ..Default::default()
        });
        let mut w =
            crate::world::World::new(3, Map::open(64, 64), vec![combat_class("cav", 22, 50)]);
        w.building_classes = vec![bc];
        w.start_match(&[0, 1]);
        w.player_mut(0).bot = true;
        w.set_resources(1, [10_000; crate::class::NUM_RESOURCES]);
        // Башня ВРАГА (владелец 1) в (32,32).
        let id = crate::construction::construct_at(&mut w, 1, 0, at(32, 32), &[], true)
            .expect("башня встала");
        w.buildings[id.index as usize].built = true;
        w
    }

    /// `towerMap` (`unit.script:3394`, `:3415`, `:3427`): вклад башни —
    /// `5·100/attPause` в ячейках круга `radiusMax / 4`.
    ///
    /// Пауза 20 тиков = 1 секунда, значит опасность 500. Сцена стои́т РЯДОМ с
    /// границей: ячейка на радиусе накрыта, следующая — уже нет.
    #[test]
    fn tower_danger_fills_a_circle_of_cells() {
        let w = tower_world();
        let (gx, gz) = (scan_cell(at(32, 32).x), scan_cell(at(32, 32).y));
        assert_eq!(
            super::tower_danger_at_cell(&w, 0, gx, gz),
            Fx::from_num(500),
            "5·100 / (20 тиков / 20) = 500"
        );
        // Радиус 8 тайлов = 2 ячейки: (2,0) внутри, (3,0) снаружи.
        assert_eq!(
            super::tower_danger_at_cell(&w, 0, gx + 2, gz),
            Fx::from_num(500),
            "ячейка ровно на радиусе — внутри"
        );
        assert_eq!(
            super::tower_danger_at_cell(&w, 0, gx + 3, gz),
            Fx::ZERO,
            "за радиусом — ноль"
        );
        // Своя башня в опасность не идёт: гейт `is_enemy` (`AIL:993-1001`).
        assert_eq!(
            super::tower_danger_at_cell(&w, 1, gx, gz),
            Fx::ZERO,
            "для владельца башни она не опасна"
        );
    }

    /// `individual.attackRate` (`unit.script:3385`) множит паузу: башня с
    /// ускорением вдвое опаснее.
    #[test]
    fn the_attack_rate_scales_the_danger() {
        let mut w = tower_world();
        w.buildings[0].attack_rate = Fx::ONE / 2;
        let (gx, gz) = (scan_cell(at(32, 32).x), scan_cell(at(32, 32).y));
        assert_eq!(
            super::tower_danger_at_cell(&w, 0, gx, gz),
            Fx::from_num(1000),
            "пауза вдвое короче — опасность вдвое больше"
        );
    }

    /// `_ai_GetArmyDanger` (`WAI:1963-1979`) берёт МАКСИМУМ по пяти ячейкам на
    /// элемент: своей и четырём диагоналям ±2. Значит армия «чувствует» башню
    /// раньше, чем встанет на её клетку.
    #[test]
    fn army_danger_probes_four_diagonals() {
        let w = tower_world();
        // Точка в 8 ячейках от башни: сама ячейка чистая, диагонали тоже.
        let far = at(32 + 8 * 4, 32);
        assert_eq!(super::army_danger(&w, 0, 1, far, far), Fx::ZERO);
        // Точка в ДВУХ ячейках от края круга по диагонали: своя ячейка чистая,
        // а проба со сдвигом −2 попадает в круг.
        let (gx, gz) = (scan_cell(at(32, 32).x), scan_cell(at(32, 32).y));
        let probe = at(i64::from((gx + 4) * 4 + 2), i64::from((gz + 2) * 4 + 2));
        assert!(
            super::tower_danger_at_cell(&w, 0, scan_cell(probe.x), scan_cell(probe.y)) == Fx::ZERO,
            "сцена: сама ячейка чистая"
        );
        assert!(
            super::army_danger(&w, 0, 1, probe, probe) > Fx::ZERO,
            "но диагональ ±2 достаёт до круга"
        );
    }

    /// `VectorRotateY(dir, +90)` (`AIL:656`) — обратное к тому же вызову с
    /// `-90`, который уже перенесён в сетке сборной группы как `(y, −x)`
    /// (`writemove.inc:27`). Значит `+90` даёт `(−y, x)`.
    ///
    /// Знак наблюдаем: он решает, какой элемент встанет СЛЕВА от направления,
    /// а какой справа.
    #[test]
    fn hdir_is_the_inverse_of_the_write_move_swap() {
        let minus90 = |d: V2| V2::new(d.y, -d.x); // `world/issue.rs`
        for d in [v(1, 0), v(0, 1), v(-1, 0), v(0, -1)] {
            assert_eq!(minus90(super::hdir(d)), d, "+90 и −90 обязаны гаситься");
        }
        assert_eq!(super::hdir(v(1, 0)), v(0, 1));
        // Четыре поворота — полный круг.
        let mut r = v(1, 0);
        for _ in 0..4 {
            r = super::hdir(r);
        }
        assert_eq!(r, v(1, 0));
    }

    /// ОДИН элемент — решётка вырождается в саму точку. Это тот инвариант, на
    /// котором держится «поведение не изменилось, пока ИИ не собирает отряды».
    #[test]
    fn a_single_element_stands_exactly_on_the_point() {
        assert_eq!(super::grid_slots(1, v(10, 20), v(1, 0)), vec![v(10, 20)]);
        assert_eq!(super::grid_slots(1, v(10, 20), v(0, 1)), vec![v(10, 20)]);
    }

    /// `AIL:626-627`, `:663-669` на четырёх элементах: `cols = ceil(√4) = 2`,
    /// `rows = 2`, полушаги ±3 тайла (6/2) по обеим осям.
    #[test]
    fn four_elements_make_a_two_by_two_square() {
        // dir = +X, значит hdir = +Y (`AIL:656`).
        let s = super::grid_slots(4, v(0, 0), v(1, 0));
        // dir даёт вклад в X, hdir — в Y, поэтому первая координата это
        // смещение ПО НАПРАВЛЕНИЮ (ряды), вторая — поперёк (столбцы).
        assert_eq!(
            s,
            vec![
                v(3, 3),   // col 0, row 0: +3 вперёд, +3 влево
                v(3, -3),  // col 1, row 0
                v(-3, 3),  // col 0, row 1
                v(-3, -3), // col 1, row 1
            ],
            "шаг 6 тайлов (`G:600-601`), центр решётки в точке приказа"
        );
    }

    /// Нечётное число элементов: `cols = ceil(√5) = 3`, `rows = ceil(5/3) = 2`.
    /// Деления `(cols−1)/2` и `(rows−1)/2` у оригинала ВЕЩЕСТВЕННЫЕ, поэтому
    /// у двух строк центр приходится на полушаг.
    #[test]
    fn five_elements_use_three_columns_and_a_half_step() {
        let s = super::grid_slots(5, v(0, 0), v(1, 0));
        assert_eq!(s.len(), 5);
        // i=0: col 0, row 0 -> offHDir = (1-0)*6 = 6 (в Y), offDir = 3 (в X)
        assert_eq!(s[0], v(3, 6));
        // i=2: col 2, row 0 -> offHDir = (1-2)*6 = -6
        assert_eq!(s[2], v(3, -6));
        // i=4: col 1, row 1 -> offHDir = 0, offDir = (0.5-1)*6 = -3
        assert_eq!(s[4], v(-3, 0));
    }

    /// `AIL:677-681`: не прошла трасса — элемент ставится РОВНО в точку
    /// приказа. Сцена стои́т РЯДОМ с границей: стена ровно между точкой и
    /// слотом против свободного коридора в полтайла от неё.
    #[test]
    fn a_blocked_slot_falls_back_to_the_point() {
        let mut map = Map::open(32, 32);
        // Стена в столбце 12 — между точкой (10,10) и слотом (16,10).
        for y in 0..32 {
            map.set_blocked(12, y, true);
        }
        let pos = Map::tile_center(10, 10);
        let far = Map::tile_center(16, 10);
        assert_eq!(
            super::traced_slot(&map, pos, far),
            pos,
            "через стену — нельзя"
        );
        let near = Map::tile_center(11, 10);
        assert_eq!(
            super::traced_slot(&map, pos, near),
            near,
            "по эту сторону стены — можно"
        );
    }

    /// `AIL:671-673`, `:688-692`: центр взвешен ЧИСЛОМ ЮНИТОВ в элементе, а
    /// не числом элементов.
    #[test]
    fn the_center_is_weighted_by_headcount() {
        let c = super::weighted_center(&[(v(0, 0), 1), (v(8, 0), 3)]).expect("центр есть");
        assert_eq!(c, v(6, 0), "три четверти пути к большему элементу");
        assert_eq!(super::weighted_center(&[]), None);
        assert_eq!(super::weighted_center(&[(v(1, 1), 0)]), None);
    }

    fn combat_class(sid: &str, usage: i64, aiforce: i64) -> UnitClass {
        let mut c = crate::scenario::m1_classes()[0].clone();
        c.sid = sid.into();
        c.usage = usage;
        c.aiforce = aiforce;
        c
    }

    /// Мир открытой карты с одним land-регионом и двумя игроками-врагами
    /// (bot = 0, враг = 1).
    fn world_with(units: &[(u8, i64, i64, i32, i32)]) -> World {
        // classes: [0]=lightinfantry force10, [1]=cannon force1, [2]=mortar force0
        let classes = vec![
            combat_class("inf", 20, 10),
            combat_class("cannon", 10, 1),
            combat_class("mortar", 9, 0),
            combat_class("tower_none", 5, 0),
        ];
        let mut w = World::new(1, Map::open(64, 64), classes);
        for &(owner, usage, _force, tx, ty) in units {
            let class = match usage {
                20 => 0u16,
                10 => 1,
                9 => 2,
                _ => 3,
            };
            let pos = V2::new(Fx::from_num(tx), Fx::from_num(ty));
            w.spawn(owner, class, pos);
        }
        w
    }

    /// §12.1: две группы в ячейках (10,10) и (11,11) — ОДИН кластер (8-связны);
    /// (10,10) и (12,12) — ДВА.
    #[test]
    fn clustering_is_eight_connected() {
        // ячейка = 4 тайла: центр ячейки (10,10) ~ тайл 42.
        let adjacent = world_with(&[(1, 20, 10, 42, 42), (1, 20, 10, 46, 46)]);
        let mut w = adjacent;
        let cl = enemy_clusters(&mut w, 0);
        assert_eq!(cl.len(), 1, "диагональные соседи — один кластер");

        let mut w2 = world_with(&[(1, 20, 10, 42, 42), (1, 20, 10, 50, 50)]);
        let cl2 = enemy_clusters(&mut w2, 0);
        assert_eq!(cl2.len(), 2, "через ячейку — два кластера");
    }

    /// §12.2: габарит в ячейках и расстояние 0 внутри прямоугольника. Связная
    /// цепочка ячеек (10,10)-(11,11)-(12,11)-(13,12) даёт габарит (10..13,10..12).
    #[test]
    fn bbox_and_zero_distance_inside() {
        let mut w = world_with(&[
            (1, 20, 10, 42, 42), // ячейка (10,10)
            (1, 20, 10, 46, 46), // (11,11)
            (1, 20, 10, 50, 46), // (12,11)
            (1, 20, 10, 54, 50), // (13,12)
        ]);
        let cl = enemy_clusters(&mut w, 0);
        assert_eq!(cl.len(), 1, "цепочка 8-связна — один кластер");
        let c = &cl[0];
        assert_eq!((c.min_x, c.max_x, c.min_y, c.max_y), (10, 13, 10, 12));
        // Точка ВНУТРИ прямоугольника (тайл 46 → ячейка 11): расстояние 0.
        let inside = V2::new(Fx::from_num(46), Fx::from_num(46));
        assert_eq!(dist_to_cluster(inside, c.region, c), Fx::ZERO);
    }

    /// §12.3: другой регион → MaxFloat, кластер «не виден».
    #[test]
    fn different_region_is_unreachable() {
        let mut w = world_with(&[(1, 20, 10, 42, 42)]);
        let cl = enemy_clusters(&mut w, 0);
        let c = &cl[0];
        // Тот же регион — конечное расстояние.
        assert!(
            dist_to_cluster(V2::new(Fx::from_num(4), Fx::from_num(4)), c.region, c) < max_dist()
        );
        // Регион армии = 999 (не совпадает) → недостижимо.
        assert_eq!(
            dist_to_cluster(V2::new(Fx::from_num(4), Fx::from_num(4)), 999, c),
            max_dist()
        );
        // Регион армии -1 (не определился) → тоже недостижимо (ловушка §3.9).
        assert_eq!(
            dist_to_cluster(V2::new(Fx::from_num(4), Fx::from_num(4)), -1, c),
            max_dist()
        );
    }

    /// §12.4: `force` НЕ включает мортиры (aiforce 0), `landCount` — включает.
    #[test]
    fn force_excludes_mortars_landcount_includes() {
        // один пехотинец (force 10) + одна мортира (force 0) в одной ячейке.
        let mut w = world_with(&[(1, 20, 10, 42, 42), (1, 9, 0, 43, 43)]);
        let cl = enemy_clusters(&mut w, 0);
        assert_eq!(cl.len(), 1);
        let c = &cl[0];
        assert_eq!(c.force, 10, "мортира весит ноль");
        assert_eq!(c.mortars, 1);
        assert_eq!(c.infantry, 1);
        assert_eq!(c.land_count, 2, "landCount считает и мортиру");
    }

    /// Врагов нет (все свои) → кластеров нет.
    #[test]
    fn no_enemies_no_clusters() {
        let mut w = world_with(&[(0, 20, 10, 42, 42)]);
        assert!(enemy_clusters(&mut w, 0).is_empty());
    }
}
