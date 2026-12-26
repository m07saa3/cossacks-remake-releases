//! Территории мирного времени: карта владения ячейками скан-сетки
//! (`gScanGrid[..].owner`, `FillOwnerMap`).
//!
//! Спека — `docs/spec/match-options.md` §2.3-2.4 (планка **data**), разбор
//! решений порта — `docs/design/m5-economy-frame.md` §4. Пути ссылок — от
//! `D:\SteamLibrary\steamapps\common\Cossacks 3\data\`.
//!
//! # Зачем это состояние
//!
//! Мирное время в Cossacks 3 не «запрет войны», а ТЕРРИТОРИАЛЬНОЕ правило: на
//! своей земле юнит воюет как обычно (и убивает зашедшего с одного попадания),
//! на чужой — не видит никого и гибнет сам. Все три механизма (§2.4 спеки)
//! читают одну и ту же величину — владельца ячейки 4×4 тайла, — поэтому она
//! обязана лежать в [`crate::World`]: без неё узлы разойдутся молча.
//!
//! Сетка заполняется ОДИН раз, при подъёме партии ([`crate::start::deploy`]),
//! из тех же стартовых точек, что раздаются игрокам; после этого не меняется.
//! Оригинал зовёт `FillOwnerMap` ВСЕГДА (dogenerate.inc:2062), даже когда
//! перемирия нет, — читают сетку только предикаты под флагом `gbool_peacemode`.
//!
//! # Чего здесь нет
//!
//! **Пограничные столбы** (`SetupBorderObjects`, dogenerate.inc:1430-1527) —
//! чистая декорация: у `ptborder` нет ни маски занятости
//! (ref/refmisc.prop:39-40), ни footprint'а, границу нельзя ни проломить, ни
//! на неё опереться. Заводить их объектами значило бы посадить в снапшот и в
//! state-hash тысячи бесполезных сущностей; клиент при желании нарисует их сам
//! по этой же сетке (спека §12, вопрос 3).

use crate::fx::V2;
use serde::{Deserialize, Serialize};

/// `gc_scangrid_size = 4` тайла на ячейку (dmscript.global:55).
pub const CELL: i32 = 4;

/// «Ничья земля»: `owner = −1` у ячеек вокруг незанятой стартовой точки
/// (dogenerate.inc:1386, `arrStartPosBusy[i] = −1`).
pub const NOBODY: i8 = -1;

/// Карта владения ячейками (`gScanGrid[gridX, gridY].owner`).
///
/// Размерность у оригинала фиксированная — 160×160 ячеек на карту до 640×640
/// тайлов (dmscript.global:56-59); у нас `ceil(W/4) × ceil(H/4)`, потому что
/// карты меньше и координаты начинаются в нуле (спека §9.4). Наблюдаемого
/// расхождения быть не должно: сетка всё равно накрывает карту целиком.
///
/// Пустая сетка (`cells.is_empty()`) значит «территорий нет» — так живут
/// песочница редактора и весь корпус золотых реплеев, у которых
/// `Replay::start = None`. Это НЕ особое состояние, а сжатая запись сетки, вся
/// заполненная [`NOBODY`]: `FillOwnerMap` первым делом кладёт
/// `owner := −1` во ВСЕ ячейки (dogenerate.inc:1377) и оставляет их такими
/// везде, куда не дошла волна от стартовых точек. Ноль точек — ноль волн,
/// значит вся карта ничейная (см. [`Territory::owner_at`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Territory {
    /// Ячеек по X.
    countx: u16,
    /// Ячеек по Y.
    county: u16,
    /// Владелец ячейки, row-major (`y*countx + x`); [`NOBODY`] — ничья.
    cells: Vec<i8>,
}

impl Territory {
    /// Сетки нет вовсе (песочница, карта без стартовых точек).
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Размерность сетки в ячейках.
    pub fn dims(&self) -> (u16, u16) {
        (self.countx, self.county)
    }

    /// Ячейка, которой принадлежит точка: `gridX = floor(x/4)`
    /// (`_misc_PosToScanGridIndices`, misc.script:1968-1969; у оригинала там
    /// ещё сдвиг на полкарты, потому что его начало координат в центре).
    pub fn cell_of(pos: V2) -> (i32, i32) {
        let (tx, ty) = crate::map::Map::tile_of(pos);
        (tx.div_euclid(CELL), ty.div_euclid(CELL))
    }

    /// Владелец ячейки под точкой; `None` — точка ВНЕ сетки. У оригинала это
    /// `Result := False` у `_misc_PosToScanGridIndices` (misc.script:1970).
    ///
    /// Сетки нет вовсе (`cells` пуст) — вся карта [`NOBODY`]: у оригинала
    /// решётка существует всегда и после `FillOwnerMap` без единой стартовой
    /// точки состоит из одних `owner = −1` (dogenerate.inc:1377). Поэтому
    /// «территорий нет» = «вся карта ничейная», а не «вопрос не задан»:
    /// перемирие в таком мире не защищает никого (N-K24).
    pub fn owner_at(&self, pos: V2) -> Option<i8> {
        if self.is_empty() {
            return Some(NOBODY);
        }
        let (gx, gy) = Self::cell_of(pos);
        if gx < 0 || gy < 0 || gx >= i32::from(self.countx) || gy >= i32::from(self.county) {
            return None;
        }
        self.cells
            .get(gy as usize * self.countx as usize + gx as usize)
            .copied()
    }

    /// `_misc_IsCorrectScanCellOwner(plInd, gridX, gridY)` (misc.script:2422-2425)
    /// в предположении «перемирие идёт»:
    ///
    /// ```text
    /// (owner ячейки < 0) or (owner ячейки = plInd)
    /// ```
    ///
    /// То есть искать врага можно в СВОЕЙ и в НИЧЕЙНОЙ ячейке, в чужой —
    /// нельзя. Вне сетки — `true`: у оригинала предикат вызывается уже
    /// готовыми индексами ячейки и такой ветки не имеет (спека §8.3).
    pub fn cell_ok(&self, owner: u8, pos: V2) -> bool {
        match self.owner_at(pos) {
            None => true,
            Some(o) => o < 0 || o == owner as i8,
        }
    }

    /// `_unit_IsOnEnemyTerritory(hnd, pObj)` (unit.script:11618-11627):
    /// `owner ячейки <> pObj.pl`. Позиция вне сетки — `false`, то есть «своя
    /// земля» (unit.script:11625-11626).
    ///
    /// Ничейная ячейка (`owner = −1`) для урона считается ЧУЖОЙ обоим
    /// (`−1 <> pl` истинно) — спека §8.2. Отсюда же и мир БЕЗ территорий:
    /// пустая сетка ничейная целиком ([`Territory::owner_at`]), значит оба
    /// участника любой стычки «в гостях» и урон идёт по обычным правилам
    /// (miscext2.script:311-312).
    pub fn on_foreign(&self, owner: u8, pos: V2) -> bool {
        match self.owner_at(pos) {
            None => false,
            Some(o) => o != owner as i8,
        }
    }

    /// `FillOwnerMap(spCount)` (dogenerate.inc:1370-1428) — волна по четырём
    /// соседям от стартовых точек.
    ///
    /// `points` — ВСЕ стартовые точки карты вместе с занявшим их слотом
    /// ([`NOBODY`], если точка осталась пустой): это ровно `arrStartPos` и
    /// `arrStartPosBusy` оригинала. Незанятая точка тоже сеет волну — так
    /// вокруг неё и появляется ничейная зона.
    ///
    /// Метрика манхэттенская (4-связность), а не евклидова: границы выходят
    /// ромбами. Ничьи разрешаются ПОРЯДКОМ ОБХОДА (`i` снаружи, `j` внутри,
    /// :1397-1398) — `CheckOwnerDist` пишет только в ещё не занятую ячейку
    /// (`dist < 0`, :1363), поэтому первый писатель выигрывает.
    pub fn fill(map_w: u32, map_h: u32, points: &[(V2, i8)]) -> Territory {
        let countx = (map_w as usize).div_ceil(CELL as usize);
        let county = (map_h as usize).div_ceil(CELL as usize);
        if countx == 0 || county == 0 {
            return Territory::default();
        }
        let n = countx * county;
        let mut cells = vec![NOBODY; n];
        // `dist < 0` — «ячейка ещё не занята» (:1377-1378).
        let mut dist = vec![-1i32; n];
        let mut checked = vec![false; n];
        let idx = |gx: usize, gy: usize| gy * countx + gx;

        let mut seeded = false;
        for (pos, owner) in points {
            let (gx, gy) = Territory::cell_of(*pos);
            if gx < 0 || gy < 0 || gx as usize >= countx || gy as usize >= county {
                continue;
            }
            let c = idx(gx as usize, gy as usize);
            cells[c] = *owner;
            dist[c] = 0;
            seeded = true;
        }
        if !seeded {
            // Ни одной точки в границах — сетки нет (у оригинала она осталась
            // бы вся `owner = −1`, что для предикатов эквивалентно «ничья
            // земля»; мы держим пустой вектор, чтобы не таскать её в снапшоте).
            return Territory::default();
        }

        // `while f do ... dist := dist+1` (:1394-1419): волна фронтами.
        let mut d = 0i32;
        loop {
            let mut work = false;
            // Порядок обхода — как в оригинале: `i` (X) снаружи, `j` (Y)
            // внутри. От него зависит, кому достанется ячейка на ничьей.
            for gx in 0..countx {
                for gy in 0..county {
                    let c = idx(gx, gy);
                    if dist[c] != d || checked[c] {
                        continue;
                    }
                    let owner = cells[c];
                    let mut spread = |nc: usize| {
                        if dist[nc] < 0 {
                            dist[nc] = d + 1;
                            cells[nc] = owner;
                        }
                    };
                    if gx > 0 {
                        spread(idx(gx - 1, gy));
                    }
                    if gx + 1 < countx {
                        spread(idx(gx + 1, gy));
                    }
                    if gy > 0 {
                        spread(idx(gx, gy - 1));
                    }
                    if gy + 1 < county {
                        spread(idx(gx, gy + 1));
                    }
                    checked[c] = true;
                    work = true;
                }
            }
            if !work {
                break;
            }
            d += 1;
        }

        Territory {
            countx: countx as u16,
            county: county as u16,
            cells,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: i32, y: i32) -> V2 {
        V2::from_int(x, y)
    }

    /// Ячейка — четыре тайла: `floor(x/4)` (misc.script:1968-1969).
    #[test]
    fn cell_is_four_tiles() {
        assert_eq!(Territory::cell_of(at(0, 0)), (0, 0));
        assert_eq!(Territory::cell_of(at(3, 3)), (0, 0));
        assert_eq!(Territory::cell_of(at(4, 0)), (1, 0));
        assert_eq!(Territory::cell_of(at(9, 17)), (2, 4));
    }

    /// Точка со стартовой позицией принадлежит своему слоту, а середина между
    /// двумя точками достаётся той, что раньше по обходу (`i` снаружи).
    #[test]
    fn wave_splits_the_map_between_two_points() {
        // 32×8 тайлов = 8×2 ячейки; точки в ячейках 0 и 7 одной строки.
        let t = Territory::fill(32, 8, &[(at(2, 2), 0), (at(29, 2), 1)]);
        assert_eq!(t.dims(), (8, 2));
        assert_eq!(t.owner_at(at(2, 2)), Some(0));
        assert_eq!(t.owner_at(at(29, 2)), Some(1));
        // Ячейка 3 ближе к нулевой, ячейка 4 — к седьмой.
        assert_eq!(t.owner_at(at(13, 2)), Some(0));
        assert_eq!(t.owner_at(at(17, 2)), Some(1));
    }

    /// Незанятая точка (`arrStartPosBusy = −1`) сеет НИЧЕЙНУЮ зону.
    #[test]
    fn unoccupied_point_seeds_no_mans_land() {
        let t = Territory::fill(32, 8, &[(at(2, 2), 0), (at(29, 2), NOBODY)]);
        assert_eq!(t.owner_at(at(29, 2)), Some(NOBODY));
        // Ничья ячейка: искать врага там можно всем, а урон в ней «чужой» обоим.
        assert!(t.cell_ok(0, at(29, 2)));
        assert!(t.cell_ok(1, at(29, 2)));
        assert!(t.on_foreign(0, at(29, 2)));
        assert!(t.on_foreign(1, at(29, 2)));
    }

    /// Волна манхэттенская: на равном расстоянии по 4-связности выигрывает
    /// меньший `x` (порядок обхода), а не геометрия.
    #[test]
    fn ties_are_resolved_by_traversal_order() {
        // 8×8 тайлов = 2×2 ячейки: точки в (0,0) и (1,1), диагональ.
        let t = Territory::fill(8, 8, &[(at(1, 1), 0), (at(5, 5), 1)]);
        // Обе оставшиеся ячейки равноудалены (dist 1 от обеих); первым по
        // обходу идёт gx=0 → он и красит (0,1), а (1,0) достаётся ему же,
        // потому что gx=0,gy=0 обрабатывается раньше gx=1,gy=1.
        assert_eq!(t.owner_at(at(1, 5)), Some(0));
        assert_eq!(t.owner_at(at(5, 1)), Some(0));
    }

    /// Вне сетки: поиск разрешён, земля «своя» (unit.script:11625-11626).
    #[test]
    fn outside_the_grid_is_home() {
        let t = Territory::fill(8, 8, &[(at(1, 1), 0)]);
        let far = at(100, 100);
        assert_eq!(t.owner_at(far), None);
        assert!(t.cell_ok(3, far));
        assert!(!t.on_foreign(3, far));
    }

    /// Пустая сетка = вся карта НИЧЕЙНАЯ (dogenerate.inc:1377: `FillOwnerMap`
    /// кладёт `owner := −1` во все ячейки и без единой стартовой точки такими
    /// их и оставляет). Значит поиск разрешён (owner < 0, misc.script:2424), а
    /// земля ЧУЖАЯ всем (`−1 <> pl`, unit.script:11624) — перемирие в таком
    /// мире не защищает никого (N-K24).
    #[test]
    fn empty_grid_is_no_mans_land() {
        let t = Territory::default();
        assert!(t.is_empty());
        assert_eq!(t.owner_at(at(5, 5)), Some(NOBODY));
        assert!(t.cell_ok(1, at(5, 5)));
        assert!(t.on_foreign(1, at(5, 5)));
        // И у слота 0 тоже: ничейная земля своей не бывает ни для кого.
        assert!(t.on_foreign(0, at(5, 5)));
    }
}
