//! Пространственные решётки: односвязные списки объектов по клеткам карты.
//! Derived-данные (не состояние): пересобираются каждый тик, в снапшот и
//! hash не входят.
//!
//! # Две решётки, а не одна
//!
//! В оригинале их четыре ([`docs/spec/perception.md`] §1.1), и первые две —
//! те, без которых радиусные запросы упираются в полный перебор:
//!
//! | Оригинал | Ячейка | Что лежит | У нас |
//! |---|--:|---|---|
//! | `gScanGrid` | 4 тайла | юниты, корабли, здания, стены | [`Grid`], ячейка 1 тайл |
//! | `gResGrid` | 4 тайла | объекты окружения с `TRes` | [`NodeGrid`], ячейка 4 тайла |
//! | `gIdleGrid` | 0.8 тайла | счётчик простаивающих | нет (не нужна) |
//! | `gSoundGrid` | 8 тайлов | заявки на звук | нет (это не симуляция) |
//!
//! Три свойства решёток оригинала, без которых поведение разойдётся
//! (`perception.md` §4):
//!
//! 1. **Объект приписан ровно к ОДНОЙ ячейке — по своей точке**, а не по
//!    футпринту: здание 6×6 тайлов лежит в одной ячейке 4×4
//!    (`_unit_ScanGridProgress`, `unit.script:6899`). Отсюда все `+1` в
//!    радиусах запросов.
//! 2. **Индекс НАМЕРЕННО отстаёт**: юнит переприписывается не при движении, а
//!    по таймеру `gc_unit_TimeScanGrid = 1.675 с` плюс `uniqrnd`
//!    (`global:1478`), то есть до 2.7 с. Запросы компенсируют это лишним
//!    кольцом ячеек.
//! 3. **Ресурсы приписываются ОДИН РАЗ при рождении и не переприписываются
//!    никогда** (`_res_ResGridAdd` зовётся только из `Initial`,
//!    `env/initial.inc:71`), а ресурс на непроходимом тайле в индекс не
//!    попадает вовсе (`GetMapCollisionTag(x, z, False) = 0`, `res.script:87`).
//!
//! Из трёх у нас воспроизведены (1) и (3) — буквально, включая «ячейка по
//! точке» и `resgrid = -1` у ресурса на занятом тайле. Свойство (2)
//! СОЗНАТЕЛЬНО не воспроизводится для юнитов: наш [`Grid`] точен и
//! пересобирается каждый тик, потому что это дешевле (O(тайлы+юниты)),
//! детерминированнее и не требует персонального таймера на юнита. Разбор
//! цены — `docs/design/m5-perception-weapons.md` §4.

use crate::building::Building;
use crate::economy::ResourceNode;
use crate::map::Map;
use crate::world::Unit;

pub const NONE: u32 = u32::MAX;

/// `gc_resgrid_size = 4` тайла (`dmscript.global:63`).
pub const RES_CELL: i32 = 4;

/// `gc_scangrid_size = 4` тайла (`dmscript.global:55`).
pub const SCAN_CELL: i32 = 4;

#[derive(Clone, Debug, Default)]
pub struct Grid {
    heads: Vec<u32>,
    next: Vec<u32>,
    /// Маска владельцев в ячейке [`SCAN_CELL`]×[`SCAN_CELL`] тайлов — приём
    /// оригинала. `_misc_ScanGridCellDataCheckNeeded` (`misc.script:6606-6625`)
    /// спрашивает `grid.fPlMask and plmask` ДО того, как раскрыть содержимое
    /// ячейки, поэтому пустая или ненужная ячейка не стоит ничего. У нас та
    /// же маска: бит на владельца, 12 игроков влезают в u16.
    cell_mask: Vec<u16>,
    cell_w: i32,
    cell_h: i32,
}

impl Grid {
    /// Пересборка за O(тайлы + юниты), без аллокаций после прогрева.
    ///
    /// В списке тайла индексы идут по УБЫВАНИЮ (вставка в голову при проходе
    /// по возрастанию). Порядок фиксирован, но потребители обязаны не зависеть
    /// от него: выбор «ближайшего» — через tie-break (dist², индекс).
    pub fn rebuild(&mut self, map: &Map, units: &[Unit]) {
        self.heads.clear();
        self.heads.resize(map.tiles(), NONE);
        self.next.clear();
        self.next.resize(units.len(), NONE);
        self.cell_w = map.width().div_ceil(SCAN_CELL as u32) as i32;
        self.cell_h = map.height().div_ceil(SCAN_CELL as u32) as i32;
        self.cell_mask.clear();
        self.cell_mask
            .resize((self.cell_w * self.cell_h) as usize, 0);
        for (i, u) in units.iter().enumerate() {
            // Юнит внутри шахты снят с карты (`PlayableObject = false`,
            // units/building.inc/ontagstates.inc:170-179): его нет ни в
            // выборе целей, ни в расталкивании.
            if !u.is_playable() {
                continue;
            }
            let (tx, ty) = Map::tile_of(u.pos);
            if let Some(t) = map.idx(tx, ty) {
                self.next[i] = self.heads[t];
                self.heads[t] = i as u32;
                let (cx, cy) = (tx / SCAN_CELL, ty / SCAN_CELL);
                if cx >= 0 && cy >= 0 && cx < self.cell_w && cy < self.cell_h {
                    self.cell_mask[(cy * self.cell_w + cx) as usize] |= 1u16 << u.owner;
                }
            }
        }
    }

    /// Маска владельцев в ОКНЕ тайлов [tx0..tx1]×[ty0..ty1] включительно.
    ///
    /// Это «есть ли там вообще кто-то из этих игроков» одним взглядом: окно
    /// радиуса 14 тайлов — это 8×8 ячеек вместо 29×29 = 841 тайла. До
    /// первой пересборки возвращает «все» — фильтровать нечем.
    pub fn owners_in_window(&self, tx0: i32, ty0: i32, tx1: i32, ty1: i32) -> u16 {
        if self.cell_w <= 0 || self.cell_h <= 0 {
            return u16::MAX;
        }
        if tx1 < 0 || ty1 < 0 || tx0 >= self.cell_w * SCAN_CELL || ty0 >= self.cell_h * SCAN_CELL {
            return 0;
        }
        let cx0 = (tx0.max(0) / SCAN_CELL).min(self.cell_w - 1);
        let cy0 = (ty0.max(0) / SCAN_CELL).min(self.cell_h - 1);
        let cx1 = (tx1.max(0) / SCAN_CELL).min(self.cell_w - 1);
        let cy1 = (ty1.max(0) / SCAN_CELL).min(self.cell_h - 1);
        let mut m = 0u16;
        for cy in cy0..=cy1 {
            let row = (cy * self.cell_w) as usize;
            for cx in cx0..=cx1 {
                m |= self.cell_mask[row + cx as usize];
            }
        }
        m
    }

    /// Индексы юнитов в тайле (tx, ty); пусто вне карты или до rebuild.
    pub fn iter_tile<'a>(&'a self, map: &Map, tx: i32, ty: i32) -> impl Iterator<Item = u32> + 'a {
        let mut cur = match map.idx(tx, ty) {
            Some(t) if t < self.heads.len() => self.heads[t],
            _ => NONE,
        };
        std::iter::from_fn(move || {
            if cur == NONE {
                return None;
            }
            let i = cur;
            cur = self.next[i as usize];
            Some(i)
        })
    }
}

/// Решётка ОКРУЖЕНИЯ — аналог `gResGrid` (`classes.script:1806-2134`):
/// объекты ресурсов, ячейка 4 тайла, приписка по точке рождения.
///
/// Ячейку объекта считает не решётка, а сам объект: [`ResourceNode::grid_cell`]
/// — это `TRes.resgrid` оригинала (`dmscript.global:1786`), он вычисляется
/// один раз в [`crate::World::spawn_resource_node`] и больше не меняется
/// НИКОГДА. Поэтому пересборка решётки идёт по сохранённой ячейке, а не по
/// текущей позиции: дерево, вокруг которого потом поставили здание, остаётся в
/// своей ячейке ровно как в оригинале (`_res_ResGridRemove` тоже снимает
/// объект по `resgrid`, `res.script:108-117`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NodeGrid {
    heads: Vec<u32>,
    next: Vec<u32>,
    /// Ширина сетки в ячейках; 0 — решётка не собрана.
    cols: i32,
    rows: i32,
}

impl NodeGrid {
    /// Ячейка точки: `floor(x / 4)`. У оригинала к координате сначала
    /// прибавляется `GetMapWidth div 2` — его карта центрирована на нуле
    /// (`_misc_PosToResGridIndices`, `misc.script:1955-1962`); у нас угол карты
    /// в (0,0), поэтому смещение не нужно. Это другая система отсчёта, а не
    /// другое поведение.
    pub fn cell_of(pos: crate::fx::V2) -> (i32, i32) {
        let (tx, ty) = Map::tile_of(pos);
        (tx.div_euclid(RES_CELL), ty.div_euclid(RES_CELL))
    }

    /// Число ячеек по оси для карты шириной `tiles` тайлов.
    fn cells(tiles: i32) -> i32 {
        tiles.div_euclid(RES_CELL) + i32::from(tiles.rem_euclid(RES_CELL) != 0)
    }

    /// Пересборка за O(ячейки + ноды). Ячейка берётся из
    /// [`ResourceNode::grid_cell`]; `None` — объект вне индекса
    /// (`resgrid = -1`, `res.script:98`, `102`).
    pub fn rebuild(&mut self, map: &Map, nodes: &[ResourceNode]) {
        self.cols = Self::cells(map.width() as i32);
        self.rows = Self::cells(map.height() as i32);
        self.heads.clear();
        self.heads
            .resize((self.cols.max(0) * self.rows.max(0)) as usize, NONE);
        self.next.clear();
        self.next.resize(nodes.len(), NONE);
        for (i, n) in nodes.iter().enumerate() {
            if !n.alive {
                continue;
            }
            let Some((cx, cy)) = n.grid_cell else {
                continue;
            };
            let Some(c) = self.idx(cx, cy) else { continue };
            self.next[i] = self.heads[c];
            self.heads[c] = i as u32;
        }
    }

    fn idx(&self, cx: i32, cy: i32) -> Option<usize> {
        if cx < 0 || cy < 0 || cx >= self.cols || cy >= self.rows {
            return None;
        }
        Some((cy * self.cols + cx) as usize)
    }

    /// Решётка ещё не собиралась (мир создан или восстановлен из снапшота).
    pub fn is_empty(&self) -> bool {
        self.heads.is_empty()
    }

    /// Окно ячеек вокруг (cx, cy) с радиусом `r1` ЯЧЕЕК и клипом КАЖДОЙ
    /// стороны по отдельности — буквальный `_misc_CalcResCellsMinMax`
    /// (`misc.script:2503-2521`, тот же приём, что у `...ScanCells...`,
    /// `:2448-2466`):
    ///
    /// ```text
    /// left = x − r1;  top = y − r1;  right = left + 2*r1;  bottom = top + 2*r1
    /// каждое из четырёх — клип в [0, count−1] ПО ОТДЕЛЬНОСТИ
    /// ```
    ///
    /// Окно НЕ пересчитывается вокруг центра: у края карты оно становится
    /// несимметричным, и это наблюдаемо (`perception.md` §5.2).
    fn window(&self, cx: i32, cy: i32, r1: i32) -> (i32, i32, i32, i32) {
        let clip = |v: i32, hi: i32| v.clamp(0, (hi - 1).max(0));
        let left = clip(cx - r1, self.cols);
        let top = clip(cy - r1, self.rows);
        let right = clip(cx - r1 + 2 * r1, self.cols);
        let bottom = clip(cy - r1 + 2 * r1, self.rows);
        (left, top, right, bottom)
    }

    /// Радиус запроса в ячейках: `floor(r / gc_resgrid_size) + 1`
    /// (`_misc_MakeListEnvironmentInRadius`, `misc.script:2687`). Единица
    /// ВСЕГДА — она компенсирует и приписку по точке, и отставание индекса.
    pub fn ring_radius(r: crate::fx::Fx) -> i32 {
        (r.max(crate::fx::Fx::ZERO).to_num::<i32>()) / RES_CELL + 1
    }

    /// Окно ячеек запроса (для тестов и разбора).
    #[cfg(test)]
    fn window_for(&self, at: crate::fx::V2, r: crate::fx::Fx) -> (i32, i32, i32, i32) {
        let (cx, cy) = Self::cell_of(at);
        self.window(cx, cy, Self::ring_radius(r))
    }

    /// Индексы объектов окружения в радиусе `r` вокруг точки — кандидаты БЕЗ
    /// проверки расстояния, ровно как список оригинала при
    /// `bcheckdist = False` (`misc.script:2719`). Порядок: по ячейкам окна
    /// (x внешний, y внутренний), внутри ячейки — по списку.
    pub fn for_each_in_radius(&self, at: crate::fx::V2, r: crate::fx::Fx, mut f: impl FnMut(u32)) {
        if self.cols <= 0 || self.rows <= 0 {
            return;
        }
        let (cx, cy) = Self::cell_of(at);
        let (l, t, rgt, b) = self.window(cx, cy, Self::ring_radius(r));
        for x in l..=rgt {
            for y in t..=b {
                let Some(c) = self.idx(x, y) else { continue };
                let mut cur = self.heads[c];
                while cur != NONE {
                    f(cur);
                    cur = self.next[cur as usize];
                }
            }
        }
    }
}

/// Скан-сетка `gScanGrid` (`classes.script:6032-6136`) — ячейка 4 тайла,
/// СПИСОК объектов и маска игроков в каждой ячейке.
///
/// Зачем отдельная решётка, когда есть [`Grid`] (ячейка 1 тайл): захвату нужен
/// не «кто рядом», а **содержимое конкретной ячейки по индексу** — `Get(k)` и
/// `Count`. На них держится вся вероятностная природа скана захватчиков
/// (`_unit_SearchCapturers`, `unit.script:4641-4664`): один кандидат на ячейку
/// со случайного стартового индекса `floor(random*count)` (`:4647`). Индексный
/// доступ по односвязному списку [`Grid`] стоил бы прохода на каждый `Get`,
/// поэтому здесь CSR: `starts` + плотный `items`.
///
/// В ячейке лежат И ЮНИТЫ, И ЗДАНИЯ — как в оригинале (`unit.script:6899`,
/// `3856`): здание в кандидаты не проходит (`not bbuilding`,
/// `unit.script:4653`, `4630`), но **занимает место в `Count`**, а значит
/// сдвигает жребий; и оно же ставит свой бит в `fPlMask`, из-за чего ячейка со
/// зданием владельца пропускает союзного защитника (`miscext.script:1051`).
///
/// Порядок внутри ячейки в оригинале задаёт движок (порядок вставки в
/// `_unit_ScanGridAddUnit`) и из скриптов не выводится
/// (`capture-ally-army.md` §7 п. 10). У нас он ФИКСИРОВАН: сначала юниты по
/// возрастанию индекса, затем здания по возрастанию индекса. Это
/// детерминированно (CLAUDE.md, п. 2) и воспроизводимо после снапшота, потому
/// что решётка — derived-данные и собирается заново из [`World`].
///
/// [`World`]: crate::World
#[derive(Clone, Debug, Default)]
pub struct ScanGrid {
    cols: i32,
    rows: i32,
    /// CSR-границы ячеек: `starts[c]..starts[c+1]` — окно ячейки в `items`.
    starts: Vec<u32>,
    /// Записи ячеек: индекс юнита либо индекс здания с [`ScanGrid::BUILDING`].
    items: Vec<u32>,
    /// `fPlMask` ячейки (`classes.script:6041`): бит `1 shl id` за каждого
    /// владельца, чей объект лежит в ячейке.
    mask: Vec<u16>,
    /// Курсоры раскладки; поле, а не локальная переменная, чтобы пересборка не
    /// аллоцировала после прогрева.
    cursor: Vec<u32>,
}

impl ScanGrid {
    /// Флаг «запись — здание, а не юнит» в старшем бите.
    pub const BUILDING: u32 = 1 << 31;

    /// Ячейка точки: `floor(координата / 4)` (`_misc_PosToScanGridIndices`,
    /// `misc.script:1976-1983`; смещение на полкарты у оригинала — его система
    /// отсчёта, см. [`NodeGrid::cell_of`]).
    pub fn cell_of(pos: crate::fx::V2) -> (i32, i32) {
        let (tx, ty) = Map::tile_of(pos);
        (tx.div_euclid(SCAN_CELL), ty.div_euclid(SCAN_CELL))
    }

    /// Радиус запроса в ЯЧЕЙКАХ: `floor(r / gc_scangrid_size) + 1`
    /// (`miscext.script:977`, `994`, `1041`). Для радиуса захвата 4.0125 и
    /// защиты 7.9875 даёт `rx1 = 2`, то есть окно 5×5 ячеек.
    pub fn ring_radius(r: crate::fx::Fx) -> i32 {
        (r.max(crate::fx::Fx::ZERO).to_num::<i32>()) / SCAN_CELL + 1
    }

    /// Индекс юнита записи; `None` — запись про здание.
    pub fn unit_of(entry: u32) -> Option<usize> {
        (entry & Self::BUILDING == 0).then_some(entry as usize)
    }

    fn idx(&self, cx: i32, cy: i32) -> Option<usize> {
        if cx < 0 || cy < 0 || cx >= self.cols || cy >= self.rows {
            return None;
        }
        Some((cy * self.cols + cx) as usize)
    }

    /// Пересборка за O(ячейки + объекты) сортировкой подсчётом: сначала все
    /// юниты по возрастанию индекса, затем все здания.
    pub fn rebuild(&mut self, map: &Map, units: &[Unit], buildings: &[Building]) {
        self.cols = map.width().div_ceil(SCAN_CELL as u32) as i32;
        self.rows = map.height().div_ceil(SCAN_CELL as u32) as i32;
        let cells = (self.cols.max(0) * self.rows.max(0)) as usize;
        self.starts.clear();
        self.starts.resize(cells + 1, 0);
        self.mask.clear();
        self.mask.resize(cells, 0);
        self.cursor.clear();
        self.cursor.resize(cells, 0);
        if cells == 0 {
            self.items.clear();
            return;
        }
        // Проход 1: счётчики и маски.
        let mut total = 0usize;
        for u in units.iter() {
            if !u.is_playable() {
                continue;
            }
            let (cx, cy) = Self::cell_of(u.pos);
            if let Some(c) = self.idx(cx, cy) {
                self.starts[c + 1] += 1;
                self.mask[c] |= 1u16 << (u.owner as usize).min(crate::world::MAX_PLAYERS - 1);
                total += 1;
            }
        }
        for b in buildings.iter() {
            if !b.alive {
                continue;
            }
            let (cx, cy) = Self::cell_of(b.pos());
            if let Some(c) = self.idx(cx, cy) {
                self.starts[c + 1] += 1;
                self.mask[c] |= 1u16 << (b.owner as usize).min(crate::world::MAX_PLAYERS - 1);
                total += 1;
            }
        }
        // Префиксные суммы.
        for c in 0..cells {
            self.starts[c + 1] += self.starts[c];
            self.cursor[c] = self.starts[c];
        }
        self.items.clear();
        self.items.resize(total, NONE);
        // Проход 2: раскладка — юниты, потом здания.
        for (i, u) in units.iter().enumerate() {
            if !u.is_playable() {
                continue;
            }
            let (cx, cy) = Self::cell_of(u.pos);
            if let Some(c) = self.idx(cx, cy) {
                self.items[self.cursor[c] as usize] = i as u32;
                self.cursor[c] += 1;
            }
        }
        for (i, b) in buildings.iter().enumerate() {
            if !b.alive {
                continue;
            }
            let (cx, cy) = Self::cell_of(b.pos());
            if let Some(c) = self.idx(cx, cy) {
                self.items[self.cursor[c] as usize] = i as u32 | Self::BUILDING;
                self.cursor[c] += 1;
            }
        }
    }

    /// Содержимое ячейки в порядке вставки (`gScanGrid[x,y].Get(0..Count-1)`).
    pub fn cell(&self, cx: i32, cy: i32) -> &[u32] {
        match self.idx(cx, cy) {
            Some(c) => &self.items[self.starts[c] as usize..self.starts[c + 1] as usize],
            None => &[],
        }
    }

    /// Ячейка существует в сетке — тот же ответ, что у
    /// `_misc_PosToScanGridIndices` (`misc.script:1966-1971`): координата за
    /// краем карты даёт `False`, и вызывающий не делает ничего
    /// (`misc.script:2641`).
    pub fn has_cell(&self, cx: i32, cy: i32) -> bool {
        self.idx(cx, cy).is_some()
    }

    /// `gScanGrid[x,y].fPlMask` — биты владельцев объектов ячейки.
    pub fn mask(&self, cx: i32, cy: i32) -> u16 {
        self.idx(cx, cy).map_or(0, |c| self.mask[c])
    }

    /// Окно ячеек радиуса `r1` вокруг (cx, cy) с клипом КАЖДОЙ стороны по
    /// отдельности — `_misc_CalcScanCellsMinMax` (`misc.script:2446-2466`):
    /// у края карты окно укорачивается, а не сдвигается.
    pub fn window(&self, cx: i32, cy: i32, r1: i32) -> (i32, i32, i32, i32) {
        let clip = |v: i32, hi: i32| v.clamp(0, (hi - 1).max(0));
        (
            clip(cx - r1, self.cols),
            clip(cy - r1, self.rows),
            clip(cx - r1 + 2 * r1, self.cols),
            clip(cy - r1 + 2 * r1, self.rows),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::{Fx, V2};

    fn node(x: i64, y: i64) -> ResourceNode {
        let pos = V2::new(Fx::from_num(x), Fx::from_num(y));
        ResourceNode {
            matrix: None,
            generation: 0,
            alive: true,
            kind: crate::economy::RES_WOOD,
            art: 0,
            pos,
            hits: 10,
            field: None,
            grid_cell: Some(NodeGrid::cell_of(pos)),
            stump: false,
        }
    }

    /// `perception.md` §13 п. 1: объект приписан к ОДНОЙ ячейке по своей
    /// точке, ячейка — `floor(координата / 4)`.
    #[test]
    fn cell_is_the_point_divided_by_four() {
        assert_eq!(NodeGrid::cell_of(V2::from_int(0, 0)), (0, 0));
        assert_eq!(NodeGrid::cell_of(V2::from_int(3, 3)), (0, 0));
        assert_eq!(NodeGrid::cell_of(V2::from_int(4, 4)), (1, 1));
        assert_eq!(NodeGrid::cell_of(V2::from_int(17, 8)), (4, 2));
    }

    /// `perception.md` §13 п. 2: радиус запроса — `floor(r/4)+1` ячеек, окно
    /// клипуется ПО КАЖДОЙ СТОРОНЕ ОТДЕЛЬНО и не перецентровывается. Запрос
    /// из ячейки (2, 2) с `rx1 = 5` даёт окно 0..7, а не 0..10.
    #[test]
    fn window_clips_each_side_separately() {
        let map = Map::open(64, 64); // 16×16 ячеек
        let mut g = NodeGrid::default();
        g.rebuild(&map, &[]);
        // r = 20 тайлов ⇒ rx1 = 20/4 + 1 = 6... берём r так, чтобы rx1 = 5.
        let r = Fx::from_num(17); // floor(17/4)+1 = 5
        assert_eq!(NodeGrid::ring_radius(r), 5);
        // Центр в ячейке (2,2): тайл 8..11.
        let at = V2::from_int(9, 9);
        assert_eq!(NodeGrid::cell_of(at), (2, 2));
        assert_eq!(g.window_for(at, r), (0, 0, 7, 7));
        // Тот же запрос в середине карты симметричен.
        assert_eq!(g.window_for(V2::from_int(33, 33), r), (3, 3, 13, 13));
    }

    /// Ресурс с `grid_cell = None` (`resgrid = -1`: стоял на непроходимом
    /// тайле) в решётку не попадает вовсе — его не найдёт ни один радиусный
    /// запрос (`res.script:87`, `98`).
    #[test]
    fn node_without_cell_is_invisible_to_queries() {
        let map = Map::open(32, 32);
        let mut nodes = vec![node(10, 10), node(11, 10)];
        nodes[1].grid_cell = None;
        let mut g = NodeGrid::default();
        g.rebuild(&map, &nodes);
        let mut seen = Vec::new();
        g.for_each_in_radius(V2::from_int(10, 10), Fx::from_num(4), |i| seen.push(i));
        assert_eq!(seen, vec![0], "второй объект вне индекса");
    }

    /// Решётка отдаёт КАНДИДАТОВ, а не «всех подряд»: запрос радиуса 1 тайл
    /// в большом лесу разбирает единицы объектов, а не тысячи.
    #[test]
    fn query_visits_only_the_window() {
        let map = Map::open(128, 128);
        let mut nodes = Vec::new();
        for y in 0..100 {
            for x in 0..100 {
                nodes.push(node(x, y));
            }
        }
        let mut g = NodeGrid::default();
        g.rebuild(&map, &nodes);
        let mut seen = 0;
        g.for_each_in_radius(V2::from_int(50, 50), Fx::ONE, |_| seen += 1);
        // rx1 = 1 ⇒ окно 3×3 ячейки = 12×12 тайлов = 144 объекта.
        assert_eq!(seen, 144, "окно 3×3 ячейки по 4 тайла");
        assert!(
            seen * 60 < nodes.len(),
            "полный проход был бы в 60+ раз шире"
        );
    }

    // ---- ScanGrid (`gScanGrid`), кирпич N-K12 ----------------------------

    /// `capture-ally-army.md` §4 строки 1-2: сторона ячейки 4 тайла, а `rx1`
    /// для радиуса захвата (4.0125) и радиуса защиты (7.9875) одинаков и равен
    /// 2 — окно 5×5 ячеек. У края карты окно УКОРАЧИВАЕТСЯ, а не сдвигается
    /// (`_misc_CalcScanCellsMinMax`, `misc.script:2458-2465`).
    #[test]
    fn scan_cells_are_four_tiles_and_the_window_clips_at_the_edge() {
        assert_eq!(SCAN_CELL, 4);
        assert_eq!(ScanGrid::cell_of(V2::from_int(0, 0)), (0, 0));
        assert_eq!(ScanGrid::cell_of(V2::from_int(3, 7)), (0, 1));
        assert_eq!(ScanGrid::cell_of(V2::from_int(8, 9)), (2, 2));
        assert_eq!(ScanGrid::ring_radius(Fx::from_num(40125) / 10000), 2);
        assert_eq!(ScanGrid::ring_radius(Fx::from_num(79875) / 10000), 2);
        let map = Map::open(64, 64); // 16×16 ячеек
        let mut g = ScanGrid::default();
        g.rebuild(&map, &[], &[]);
        assert_eq!(g.window(8, 8, 2), (6, 6, 10, 10), "в середине окно 5×5");
        assert_eq!(g.window(0, 0, 2), (0, 0, 2, 2), "у угла 3×3");
        assert_eq!(g.window(15, 15, 2), (13, 13, 15, 15));
    }

    /// Содержимое ячейки и `fPlMask`: объект приписан к ОДНОЙ ячейке по своей
    /// точке (`unit.script:6899`), порядок у нас — юниты по возрастанию
    /// индекса, затем здания (`capture-ally-army.md` §7 п. 10), маска — биты
    /// владельцев ВСЕГО содержимого, включая здания (`miscext.script:1051`).
    #[test]
    fn cell_holds_units_then_buildings_and_a_player_mask() {
        let classes = crate::scenario::m1_classes();
        let mut w = crate::World::new(1, Map::open(64, 64), classes)
            .with_building_classes(vec![crate::scenario::m1_store_class()]);
        // Три юнита: два в ячейке (2,2), один в (3,2).
        w.spawn(0, 0, V2::from_int(8, 9));
        w.spawn(1, 0, V2::from_int(11, 8));
        w.spawn(1, 0, V2::from_int(13, 9));
        let mut g = ScanGrid::default();
        g.rebuild(&w.map, &w.units, &w.buildings);
        assert_eq!(g.cell(2, 2), &[0, 1], "порядок — по возрастанию индекса");
        assert_eq!(g.cell(3, 2), &[2]);
        assert_eq!(g.mask(2, 2), 0b11, "в ячейке объекты игроков 0 и 1");
        assert_eq!(g.mask(3, 2), 0b10);
        assert_eq!(g.mask(9, 9), 0, "пустая ячейка — пустая маска");
        // Здание игрока 2 в ячейке (2,2): кандидатом оно не станет, но место в
        // Count занимает и бит в маску ставит.
        w.place_building(2, 0, V2::from_int(11, 11)).expect("склад");
        g.rebuild(&w.map, &w.units, &w.buildings);
        assert_eq!(
            g.cell(2, 2),
            &[0, 1, ScanGrid::BUILDING],
            "здание идёт последним и помечено флагом"
        );
        assert_eq!(g.mask(2, 2), 0b111, "здание добавило бит своего владельца");
    }
}
