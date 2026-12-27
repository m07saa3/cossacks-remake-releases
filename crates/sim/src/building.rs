//! Здания как сущности ядра: класс (футпринт, HP, цена), экземпляр, раскладка
//! футпринта по сетке и валидация постановки.
//!
//! # Сетка и футпринт (реверс оригинала)
//!
//! Движок C3 держит карту коллизий вдвое подробнее карты тайлов:
//! `gc_MaxColMapWidth = 2*gc_MaxMapWidth` (dmscript.global:132-135),
//! `gc_collision_size = 0.5` (dmscript.global:178). Дальше эта клетка
//! называется ПОЛУТАЙЛОМ: полутайл `k` покрывает мировой отрезок
//! `[k/2, (k+1)/2)`, его центр — `k/2 + 0.25`.
//!
//! Футпринт здания — не прямоугольник, а битовая маска
//! `collisionmaskproperty.Mask` из `data/objects/buildings/<sid>.prop`
//! (у складов она вообще дырявая: занято лишь несколько опор). Раскладка
//! ячейки маски `(i, j)` в мир — `lib/misc.script:4952-4962`
//! (`_misc_CanPlaceBuilding`), та же формула в `_unit_SetTerrainCollision`
//! (unit.script:12248-12256) и `_unit_TooCloseToCollision`
//! (unit.script:12281-12289):
//!
//! ```text
//! w нечётно: testX := x + (j-(w-1)/2)/2      w чётно: testX := x + (j-w/2)/2
//! h нечётно: testY := y + (i-(h-1)/2)/2      h чётно: testY := y + (i-h/2)/2
//! ```
//!
//! Якорь здания уже снапнут в центр полутайла (`px := floor(px*2)/2+0.25`,
//! `data/gui/menu.inc/onmousedown.inc:244-247`), поэтому `2*testX` в обоих
//! случаях — целое, и обе ветки сводятся к одной целочисленной формуле:
//! смещение ячейки в полутайлах = `(j - w/2, i - h/2)` с делением нацело.
//! Именно её и считает [`Footprint::from_mask`].
//!
//! ВНИМАНИЕ (расхождение в самом оригинале): `_player_ConstructBuildingList`
//! (player.script:1516-1519) и `_unit_DoExplosion` (unit.script:1464-1467)
//! для чётного `w` берут `(j+1-w/2)/2` — на полтайла правее.
//!
//! ОБЕ формулы живут в коде, и сводить их в одну НЕЛЬЗЯ:
//!
//! * [`Footprint::cells_at`] — вариант валидации/коллизии
//!   (`_misc_CanPlaceBuilding`, misc.script:4956): занятость клеток, проверка
//!   места, занятость полуклеток в `Map`, точки сдачи ресурсов;
//! * [`Footprint::cells_at_construct`] — вариант закладки фундамента
//!   (player.script:1516-1519): ТОЛЬКО зачистка деревьев под футпринтом.
//!
//! Разница видна на любой чётной ширине (у `aushou` w = 10, у `austem` 18):
//! дерево у левого края маски оригинал НЕ сносит, а за правым — сносит.
//!
//! # Что здание делает с проходимостью
//!
//! В оригинале маску в карту коллизий пишет движок: `Priority = 80 =
//! gc_collisiontag_building` (ref/refbuilding.prop:43) и `Options { coTest =
//! True, coWrite = True }` (ref/refbuilding.prop:60-63). Соседний блок
//! `ChildrenOptions` (:64-67) — про ДЕТЕЙ объекта, у него оба флага `False`.
//! У нас — то же самое: ячейки маски инкрементируют счётчик занятости на тех
//! же ПОЛУКЛЕТКАХ ([`Map::add_occupancy`]), и поиск пути с движением ходят по
//! той же решётке. Прежнее огрубление до тайла снято пакетом Ф1
//! (docs/design/f1-terrain.md); историю см. docs/design/m4-buildings.md.

use crate::class::{NUM_KINDS, NUM_RESOURCES};
use crate::fx::{Fx, V2};
use crate::map::{Layer, Map, TAG_NONE};
use crate::production::ProduceEntry;
use serde::{Deserialize, Serialize};

/// Полутайлов в тайле по каждой оси (`gc_collision_size = 0.5`).
pub use crate::map::HALF_PER_TILE;

/// Запас вокруг футпринта при постройке, в полутайлах:
/// `rad := Round(2*colRad)` при `colRad = gc_path_mincoldist = 1`
/// (misc.script:4651 + dmscript.global:44) — здание требует тайл чистого
/// места вокруг каждой своей ячейки. Шахты зовут проверку с `colRad = 0`
/// (gui/menu.inc/onmousedown.inc:240), поэтому запас — параметр класса.
pub const CLEARANCE_DEFAULT: i32 = 2;

/// `gc_obj_usage_center` (dmscript.global:310) — РАТУША. Единственное место,
/// где ядро её опознаёт, — проверка живости игрока: достроенная ратуша держит
/// игрока в игре, даже если у него не осталось ни одного крестьянина
/// (`units/global.inc/progress.inc:114`, см. [`crate::victory`]).
pub const USAGE_CENTER: i64 = 3;

/// `gc_obj_usage_mine` (dmscript.global:314): шахта строится вплотную к
/// месторождению и потому идёт без запаса.
pub const USAGE_MINE: i64 = 7;

/// `gc_obj_usage_tower = 5` (dmscript.global:312) — БАШНЯ. Ставится
/// `SetObjBuildingBaseSettings(objprop, False, 500, gc_obj_usage_tower)` ровно
/// в двух местах: башня `<common>tow` (unit.script:2224) и блокгауз
/// `misblg`/`misblg2` (unit.script:2540). Это НЕ «здание с оружием»:
/// португальский порт `porpor` тоже стреляет и тоже несёт
/// `bartprepare` (unit.script:2171), но его usage — [`USAGE_PORT`].
///
/// Ядро смотрит на него в двух местах: привлекательность зоны для бота
/// (`_unit_GetAttract`, unit.script:178 — см. [`crate::zones`]) и приказ
/// «стоп», который из всех зданий слушает только башня
/// (`units/global.inc/readstop.inc:19`, `_player_StopSelectedUnits`,
/// player.script:569 — см. [`crate::command::Command::StopBuildings`]).
pub const USAGE_TOWER: i64 = 5;

/// `gc_obj_usage_port` (dmscript.global:326) — ПОРТ. Опознаётся ради двух
/// исключений оригинала: точка выхода порта берётся не из `ExitPoints`, а из
/// `_misc_GetPortResourcePoint` (unit.script:4438-4439), и временную точку
/// сбора порту не сдвигают (building.inc/nothing.inc:441, [`crate::rally`]).
pub const USAGE_PORT: i64 = 19;

/// `gc_obj_usage_hardwall` / `gc_obj_usage_weakwall` (dmscript.global:319-320).
/// ВНИМАНИЕ: через usage стену опознаёт `_misc_CanPlaceBuilding`
/// (misc.script:4656) — ради послаблений при стыковке (см.
/// [`check_place_bwall`] и [`crate::wall::wall_block`]) — и цепная смерть
/// `_misc_DoWallDamage` (miscext2.script:243-244). Всё остальное (в том числе
/// две стадии недостроя, units/building.inc/ontagstates.inc:247) смотрит на
/// `objprop.bwall` — см. [`BuildingClass::bwall`]. На деле два признака
/// совпадают: `objprop.bwall := True` и `objprop.usage :=
/// gc_obj_usage_hard/weakwall` присваиваются парой и ровно в двух местах
/// (unit.script:2264-2265, 2298-2301).
pub const USAGE_HARDWALL: i64 = 12;
pub const USAGE_WEAKWALL: i64 = 13;

/// Потолок числа точек строителя, он же потолок одновременных строителей:
/// `gc_MaxBuilderCount` (dmscript.global:159), применяется в
/// `_unit_AddBuilderPoint` (unit.script:8690-8695).
pub const MAX_BUILDER_COUNT: usize = 30;

/// Футпринт: маска занятости в полутайлах.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Footprint {
    /// Габарит исходной маски (столбцы/строки .prop).
    pub w: u16,
    pub h: u16,
    /// Смещения занятых ячеек от якорной полутайловой клетки, row-major.
    pub cells: Vec<(i16, i16)>,
}

impl Footprint {
    /// Разбор маски `.prop` (строки из '0'/'1', row-major). Строки разной
    /// длины и пустая маска дают футпринт «одна ячейка» — здание всё равно
    /// обязано что-то занимать, иначе оно не мешает никому и его нельзя
    /// снести с карты осмысленно.
    pub fn from_mask(rows: &[String]) -> Footprint {
        let h = rows.len();
        let w = rows.first().map(String::len).unwrap_or(0);
        if w == 0 || h == 0 || rows.iter().any(|r| r.len() != w) {
            return Footprint::single();
        }
        let (dw, dh) = ((w / 2) as i32, (h / 2) as i32);
        let mut cells = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            for (j, b) in row.bytes().enumerate() {
                if b == b'1' {
                    cells.push(((j as i32 - dw) as i16, (i as i32 - dh) as i16));
                }
            }
        }
        if cells.is_empty() {
            return Footprint::single();
        }
        Footprint {
            w: w as u16,
            h: h as u16,
            cells,
        }
    }

    /// Футпринт в одну полутайловую ячейку.
    pub fn single() -> Footprint {
        Footprint {
            w: 1,
            h: 1,
            cells: vec![(0, 0)],
        }
    }

    /// Прямоугольный футпринт `w×h` полутайлов (для тестов и сценариев).
    pub fn rect(w: u16, h: u16) -> Footprint {
        let rows: Vec<String> = (0..h).map(|_| "1".repeat(w as usize)).collect();
        Footprint::from_mask(&rows)
    }

    /// Занята ли ячейка исходной маски `(i = строка, j = столбец)` —
    /// `GetGameObjectCollisionMaskValueByHandle` оригинала; вне маски False.
    pub fn mask(&self, i: i32, j: i32) -> bool {
        if i < 0 || j < 0 || i >= self.h as i32 || j >= self.w as i32 {
            return false;
        }
        let (dw, dh) = ((self.w / 2) as i32, (self.h / 2) as i32);
        let cell = ((j - dw) as i16, (i - dh) as i16);
        self.cells.contains(&cell)
    }

    /// Занятые ячейки в абсолютных полутайловых координатах для якоря
    /// (раскладка `_misc_CanPlaceBuilding`, misc.script:4952-4962).
    pub fn cells_at(&self, anchor: (i32, i32)) -> impl Iterator<Item = (i32, i32)> + '_ {
        let (ax, az) = anchor;
        self.cells
            .iter()
            .map(move |(dx, dz)| (ax + *dx as i32, az + *dz as i32))
    }

    /// То же, но раскладкой ЗАКЛАДКИ ФУНДАМЕНТА: при чётной ширине
    /// `_player_ConstructBuildingList` берёт `(j+1-w/2)/2`, то есть на
    /// полтайла правее (player.script:1516-1519); по строкам формула та же
    /// (player.script:1525 = misc.script:4962). Используется ровно в одном
    /// месте — зачистке деревьев (см. док модуля).
    pub fn cells_at_construct(&self, anchor: (i32, i32)) -> impl Iterator<Item = (i32, i32)> + '_ {
        let shift = i32::from(self.w.is_multiple_of(2));
        let (ax, az) = anchor;
        self.cells
            .iter()
            .map(move |(dx, dz)| (ax + *dx as i32 + shift, az + *dz as i32))
    }
}

// ---- Точки строителя ---------------------------------------------------

/// Шаг постановки точек вдоль контура, мировые единицы: `gc_BuilderDist = 1.0`
/// (dmscript.global:160). Ячейка контура — `cellSize = 0.5`
/// (unit.script:8712), поэтому точка ставится ровно через шаг.
const BUILDER_DIST_CELLS: u32 = 2;

/// Сдвиг точки наружу от центра здания: `gc_BuilderShift = 0.5`
/// (dmscript.global:161), последний цикл `_unit_CalcBuilderPoints`
/// (unit.script:9042-9057).
fn builder_shift() -> Fx {
    Fx::ONE / 2
}

/// Направления круговой раскладки для объекта БЕЗ маски коллизий:
/// 20 точек радиусом 2.5 через `deltaangle = 360/20` (unit.script:9028-9039).
/// Таблица — cos/sin кратных 18° в десятитысячных: тригонометрии в ядре нет,
/// а список констант точен и детерминирован.
const CIRCLE_COS: [i64; 20] = [
    10000, 9511, 8090, 5878, 3090, 0, -3090, -5878, -8090, -9511, -10000, -9511, -8090, -5878,
    -3090, 0, 3090, 5878, 8090, 9511,
];
const CIRCLE_SIN: [i64; 20] = [
    0, 3090, 5878, 8090, 9511, 10000, 9511, 8090, 5878, 3090, 0, -3090, -5878, -8090, -9511,
    -10000, -9511, -8090, -5878, -3090,
];

/// Мировая координата УГЛА сетки маски относительно выровненного якоря:
/// `x := (curX - cols/2)/2` (unit.script:8752-8753). Деление в скрипте
/// вещественное, поэтому для чётной маски центр приходится на угол клетки, а
/// для нечётной — на её середину; в четвертях это ровно `(2*c - n)/4`.
fn corner_world(cx: i32, cy: i32, cols: i32, rows: i32) -> V2 {
    let four = Fx::from_num(4);
    V2::new(
        Fx::from_num(2 * cx - cols) / four,
        Fx::from_num(2 * cy - rows) / four,
    )
}

/// Точки строителя класса — смещения от ВЫРОВНЕННОЙ позиции здания
/// (`_unit_GetAlignedPosition`, unit.script:8586-8607).
///
/// Реверс `_unit_CalcBuilderPoints` (unit.script:8702-9060): обход контура
/// маски коллизий шагом в клетку с постановкой точки каждые
/// `gc_BuilderDist = 1.0` тайла пути. При `dist = 1.0` и `cellSize = 0.5`
/// накопитель `dLen` принимает только значения 0 и 0.5, поэтому точка
/// приходится ровно на КАЖДЫЙ ВТОРОЙ шаг (и «хвостовая» точка
/// `if dLen > dist/2` — unit.script:9000-9005 — не ставится никогда: 0.5 не
/// больше 0.5). Итог: точек = ⌊длина контура в клетках / 2⌋, не больше
/// [`MAX_BUILDER_COUNT`].
///
/// Выбираем свободную диагональ угла до радиального сдвига
/// (unit.script:9007-9026). Для точек класса проверяем его локальную маску,
/// а коллизии соседних объектов учитываем уже при назначении строителя.
pub fn calc_builder_points(f: &Footprint) -> Vec<V2> {
    let (cols, rows) = (f.w as i32, f.h as i32);
    // Первая занятая ячейка при обходе строк (unit.script:8722-8730).
    let mut start = None;
    'scan: for i in 0..rows {
        for j in 0..cols {
            if f.mask(i, j) {
                start = Some((i, j));
                break 'scan;
            }
        }
    }
    let Some((st_row, st_col)) = start else {
        // Маски нет — 20 точек по кругу радиусом 2.5 (unit.script:9028-9039).
        let r = Fx::from_num(5) / 2;
        let ten_k = Fx::from_num(10_000);
        return (0..20)
            .map(|k| {
                let p = V2::new(
                    r * Fx::from_num(CIRCLE_COS[k]) / ten_k,
                    r * Fx::from_num(CIRCLE_SIN[k]) / ten_k,
                );
                // unit.script:9042-9055 — тот же радиальный сдвиг, что у маски.
                p + p.norm().scale(builder_shift())
            })
            .collect();
    };
    let (mut cur_row, mut cur_col) = (st_row, st_col);
    let (mut cur_x, mut cur_y) = (st_col + 1, st_row);
    let (mut dir_x, mut dir_y) = (-1i32, 0i32);

    let mut pts: Vec<V2> = Vec::new();
    let mut step: u32 = 0;
    // Страховка от зацикливания на «битой» маске: контур не длиннее
    // учетверённого числа клеток (в оригинале её роль играет сам движок).
    let limit = 4 * (cols.max(1) as u32) * (rows.max(1) as u32) + 8;
    loop {
        step += 1;
        if step.is_multiple_of(BUILDER_DIST_CELLS) && pts.len() < MAX_BUILDER_COUNT {
            // pX := x + dirX*(cellSize-len), при len = 0 это следующий угол.
            let (cx, cy) = (cur_x + dir_x, cur_y + dir_y);
            let mut p = corner_world(cx, cy, cols, rows);
            let delta = Fx::ONE / 1000;
            'diagonal: for dx in [-1, 1] {
                for dy in [-1, 1] {
                    if !f.mask(cy + (dy - 1) / 2, cx + (dx - 1) / 2) {
                        p = p + V2::new(delta * i64::from(dx), delta * i64::from(dy));
                        break 'diagonal;
                    }
                }
            }
            pts.push(p);
        }
        cur_x += dir_x;
        cur_y += dir_y;

        // Поворот черепахи (unit.script:8768-8993): дословный перенос.
        match (dir_x, dir_y) {
            (-1, 0) => {
                let ahead = if cur_y == cur_row { -1 } else { 1 };
                if f.mask(cur_row + ahead, cur_col - 1) {
                    cur_row += ahead;
                    cur_col -= 1;
                    dir_x = 0;
                    dir_y = ahead;
                } else if f.mask(cur_row, cur_col - 1) {
                    cur_col -= 1;
                } else {
                    dir_x = 0;
                    dir_y = -ahead;
                }
            }
            (1, 0) => {
                let ahead = if cur_y == cur_row { -1 } else { 1 };
                if f.mask(cur_row + ahead, cur_col + 1) {
                    cur_row += ahead;
                    cur_col += 1;
                    dir_x = 0;
                    dir_y = ahead;
                } else if f.mask(cur_row, cur_col + 1) {
                    cur_col += 1;
                } else {
                    dir_x = 0;
                    dir_y = -ahead;
                }
            }
            (0, -1) => {
                let ahead = if cur_x == cur_col { -1 } else { 1 };
                if f.mask(cur_row - 1, cur_col + ahead) {
                    cur_row -= 1;
                    cur_col += ahead;
                    dir_x = ahead;
                    dir_y = 0;
                } else if f.mask(cur_row - 1, cur_col) {
                    cur_row -= 1;
                } else {
                    dir_x = -ahead;
                    dir_y = 0;
                }
            }
            (0, 1) => {
                let ahead = if cur_x == cur_col { -1 } else { 1 };
                if f.mask(cur_row + 1, cur_col + ahead) {
                    cur_row += 1;
                    cur_col += ahead;
                    dir_x = ahead;
                    dir_y = 0;
                } else if f.mask(cur_row + 1, cur_col) {
                    cur_row += 1;
                } else {
                    dir_x = -ahead;
                    dir_y = 0;
                }
            }
            _ => break,
        }
        if cur_row == st_row && cur_col == st_col && dir_x == -1 && dir_y == 0 {
            break;
        }
        if step >= limit {
            break;
        }
    }

    // Сдвиг наружу на gc_BuilderShift (unit.script:9042-9057).
    let shift = builder_shift();
    for p in &mut pts {
        let n = p.norm();
        if n != V2::ZERO {
            *p = *p + n.scale(shift);
        }
    }
    pts
}

/// Класс здания — статика, часть состояния мира (как [`crate::UnitClass`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildingClass {
    pub sid: String,
    /// Нация, у которой числа этого sid ОТЛИЧАЮТСЯ от общих; `None` — общий
    /// набор, одинаковый у всех наций, которые это здание строят.
    ///
    /// Оригинал описывает объект по разу на нацию и внутри веток смотрит на
    /// флаги `_country_IDToBoolean(incid, …)` (unit.script:2100-2101),
    /// поэтому справочник ключуется парой (нация, sid)
    /// ([`data::BuildingSpec::cid`]). Расхождений в шиппящейся игре мало
    /// (деревянная стена и ворота у Украины, unit.script:2285-2309), и
    /// заводить по классу на каждую из 24 наций ради двух отличий значило бы
    /// раздуть таблицу вчетверо. Поэтому в ядро едет ОДИН класс на общий
    /// набор плюс по классу на каждое расхождение:
    ///
    /// * [`crate::classgen::building_index`] — общий класс sid;
    /// * [`crate::classgen::building_index_for`] — класс глазами нации.
    ///
    /// Долг: клиентский редактор ищет класс по одному sid и потому всегда
    /// берёт общий вариант — см. docs/design/m4-building-key.md.
    #[serde(default)]
    pub cid: Option<u8>,
    pub maxhp: i32,
    /// Цена [food, wood, stone, gold, iron, coal] — SetObjBasePrice
    /// (unit.script:493).
    pub price: [i64; NUM_RESOURCES],
    pub protection: [i32; NUM_KINDS],
    pub footprint: Footprint,
    /// Полная стройка в тиках: `buildtime * gc_frames_to_time *
    /// gc_buildtime_modifier` секунд (misc.script:478-482) × TICK_RATE.
    pub build_ticks: u32,
    /// СЫРОЙ аргумент `buildtime` из `SetObjBuildingProperties`
    /// (unit.script:482-483) — из него считаются доля прогресса и HP за удар
    /// молотком (`delta := gc_buildtime_progressperhit / objbase.buildtime`,
    /// units/unit.inc/onaclanimationreachedconstruct.inc:27). Хранится сырым,
    /// потому что [`BuildingClass::build_ticks`] уже округлён (150 → 937.5
    /// тика) и восстановить аргумент из него точно нельзя. 0 = «мгновенно»
    /// (ветка `buildtime = 0` оригинала, там же:29-31).
    pub buildtime: u32,
    /// `objprop.costpercent` в СОТЫХ ПРОЦЕНТА (10000 = 100 %), как у
    /// [`crate::UnitClass::cost_percent`]: каждый следующий экземпляр здания
    /// дороже в `(costpercent/100)^counter.all` (`_unit_GetCostByID`,
    /// unit.script:5656-5690). Счётчик растёт уже на фундаменте
    /// (unit.script:3844-3847).
    pub cost_percent: u32,
    /// Точки строителя — смещения от ВЫРОВНЕННОЙ позиции здания; их число и
    /// есть потолок одновременных строителей (`_unit_CalcBuilderPoints`,
    /// unit.script:8702-9060; [`calc_builder_points`]). У восьми объектов они
    /// заданы вручную в `data/game/var/objcustom.cfg` и подавляют расчёт
    /// (country.script:4110-4160).
    pub builder_points: Vec<V2>,
    /// Точки стен и ворот по вариации (`wallcustom.cfg:1-511`). Фактическая
    /// длина списка и порядок из cfg, координаты в тайлах. Пусто у классов
    /// без извлечённого справочника (включая синтетические сценарии).
    #[serde(default)]
    pub wall_builder_points: std::collections::BTreeMap<u8, Vec<V2>>,
    /// Маска варианта ворот, используемая для фактической занятости карты.
    #[serde(default)]
    pub gate_footprints: std::collections::BTreeMap<u8, Footprint>,
    /// `gc_obj_usage_*` из SetObjBuildingBaseSettings (unit.script:461).
    pub usage: i64,
    /// `objprop.bwall` — стена. НЕ выводится из [`BuildingClass::usage`]:
    /// стены ставят `objprop.usage` прямым присваиванием (unit.script:2301),
    /// мимо `SetObjBuildingBaseSettings`, поэтому у `eurswa` в спеке
    /// `usage = 0`, а `usage = 12` лежит в `extra`. Признак стены оригинал
    /// везде берёт именно из `bwall` (ontagstates.inc:247, player.script:1141,
    /// unit.script:9280).
    pub bwall: bool,
    /// `objprop.bmarket` — рынок (unit.script:2193). Это ЕДИНСТВЕННОЕ
    /// присваивание флага во всей `data`: рынков ровно четыре модели
    /// (`eurmar`, `rusmar`, `turmar`, `spamar`). Флаг нужен ядру, потому что
    /// у нас, в отличие от оригинала, обмен требует живого рынка — см.
    /// [`crate::market`] и `coverage/improvements.ron`.
    #[serde(default)]
    pub bmarket: bool,
    /// `objprop.resourcebase[res]` — склад принимает этот вид ресурса
    /// (мельница — еду, unit.script:2145; склад — дерево и камень, :2205-2209;
    /// ратуша — еду, дерево и камень, :2372-2374).
    pub resource_base: [bool; NUM_RESOURCES],
    /// Запас чистого места вокруг футпринта при постройке, в полутайлах.
    pub clearance: i32,
    /// Кого здание умеет нанимать — строка таблицы нации
    /// `gCountry[cid].fixedproduce` (country.script:2911-3116). В `.prop`
    /// зданий производственных данных нет вовсе (см. спеку §3.3), поэтому
    /// таблица приходит извне (скрипты нации), а не из спека здания.
    pub produces: Vec<ProduceEntry>,
    /// Таблицы найма портов по нации здания, включая национальные требования
    /// (country.script:3101–3111, showunitcontrol.inc:611, 640, 1210–1213).
    /// У общего класса `produces` хранит все ячейки для панели.
    pub(crate) port_rosters: std::collections::BTreeMap<u8, Vec<ProduceEntry>>,
    /// Смещение точки выхода юнита от центра здания, мировые единицы —
    /// ПОСЛЕДНЯЯ точка секции `ExitPoints` из `data/game/var/objcustom.cfg`
    /// (doprogressorders.inc:253-266, initial.inc:207-232). Нули = центр
    /// здания (ветка `exitCount = 0` оригинала).
    pub exit_point: V2,
    /// ПРЕДПОСЛЕДНЯЯ точка той же секции `ExitPoints`, мировые единицы.
    /// [`None`] — точек меньше двух (`eCount > 1` не выполнено). Читается
    /// ровно в одном месте — направление выхода новорождённого юнита
    /// (`angle := _misc_VectorAngle(1, 0, x-x1, z-z1)`, unit.script:4446-4451),
    /// см. [`crate::production`].
    #[serde(default)]
    pub exit_point_prev: Option<V2>,
    /// ВЕСЬ список `ExitPoints` в порядке файла, мировые единицы — КОРИДОР
    /// выхода новорождённого ([`crate::birth`], спека `unit-birth-exit.md`
    /// §3.1). [`Self::exit_point`] — его последняя запись,
    /// [`Self::exit_point_prev`] — предпоследняя.
    ///
    /// Точки НЕ поворачиваются по ориентации здания: `_unit_GetExitPoint`
    /// крутит их только при `_unit_IsUnit`, а это `not bbuilding`
    /// (`unit.script:4196` + `:62`).
    #[serde(default)]
    pub exit_points: Vec<V2>,
    /// ТОЧКА СДАЧИ РЕСУРСА — смещение от центра здания, мировые единицы;
    /// секция `ResourcePoint` из `data/game/var/objcustom.cfg`.
    ///
    /// «Дверь склада», к которой идёт крестьянин с полной ношей. Оригинал
    /// берёт её трижды и НИГДЕ не берёт вместо неё центр или контур:
    /// выбор ближайшего склада (`_unit_GetNearestStorehouse`,
    /// unit.script:9591), цель движения (`_unit_SetSTP`, unit.script:9626
    /// и :9642) и порог зачисления (`dstSqr < 0.5`, unit.script:9702-9705).
    /// Точка лежит у крыльца: у мельницы `eurmil` это `(-0.02, -1.61)`,
    /// у склада `eursto` — `(0.20, -1.69)`.
    ///
    /// [`Some`] с нулями — секции у объекта нет (так у испанского склада
    /// `spasto`): движок оставляет нули глобала `gCustomObjPoints`, то есть
    /// центр здания. [`None`] — класс собран руками ([`BuildingClass::simple`]
    /// в тестах и сценариях), данных оригинала у него нет вовсе; тогда
    /// [`crate::economy`] откатывается на точку подхода по контуру.
    #[serde(default)]
    pub resource_point: Option<V2>,
    /// `unitlock`: сколько таких зданий игрок может иметь одновременно; 0 —
    /// лимита нет. Из построек лимит есть только у дипцентра: 1
    /// (country.script:3123). Считается `counter.all`, то есть вместе с
    /// фундаментами (unit.script:3844) — см. [`crate::access`].
    pub unit_lock: u32,
    /// Требования к постройке — `country.accesscontrol` (country.script:519-521),
    /// проверка `readconstruct.inc:34`. Заполняет
    /// [`crate::classgen::attach_production`] из справочника наций: в `.prop`
    /// зданий этих данных нет.
    pub requirements: Vec<crate::access::Requirement>,
    /// `objprop.artdepo[0..3]` — сколько слотов лимита артиллерии даёт
    /// ДОСТРОЕННОЕ здание (unit.script:2441-2444: 5/5/10/3 у артдепо всех
    /// наций; складывается в `artlimit` при достройке, unit.script:3826-3830).
    /// Нули — здание артиллерийского лимита не даёт (`bartdepo = False`).
    pub artdepo: [u32; crate::access::NUM_ARTILLERY_TYPES],
    /// `objprop.farm` — сколько жилых мест даёт ДОСТРОЕННОЕ здание
    /// (`gPlayer[pl].farm += objprop.farm`, unit.script:3804-3805). Ненулевой
    /// ровно у четырёх типов: ратуша `cen` 100 (unit.script:2375; rus 75 — :2383,
    /// ukr 200 — :2387, alg 50 — :2396), дом `hou` 25 у всех наций (:2404),
    /// казармы XVII в. `bar` 150 (:2473; rus 25 — :2477, ukr 75 — :2481,
    /// tur/alg 50 — :2485), казармы XVIII в. `ba2` 250 (:2494; sco 150 — :2498).
    /// Больше жильё не даёт ничто: во всём дереве скриптов `objprop.farm :=`
    /// встречается ровно 11 раз, все — между unit.script:2375 и :2498.
    /// См. [`crate::population`].
    pub farm: u32,
    /// `objprop.peasantabsorber` — сколько крестьян вмещает здание
    /// (unit.script:2315: у шахты 5). Ненулевой только у шахт; вместе с
    /// `individual.addpeasantabsorber` даёт вместимость ([`crate::mine`]).
    pub peasant_absorber: u32,
    /// `objprop.produce[res]` — сколько единиц ресурса в «доходную ставку»
    /// добавляет ОДИН сидящий внутри крестьянин (unit.script:2319-2321: 13).
    /// Ставка в секунду = `produce * 32 / 250` (player.script:250-256).
    pub produce: [i64; NUM_RESOURCES],
    /// `objprop.exitMaxDelay` в ТИКАХ — пауза между выпусками наружу
    /// (unit.script:2317: 0.5 с = 10 тиков; unit.script:12181).
    pub exit_delay_ticks: u16,

    // ---- Бой (пакет Я2, docs/design/ya2-damage.md) --------------------
    /// `objbase.shield` — ЕДИНСТВЕННАЯ броня здания: `SetObjBaseProtection`
    /// во всём блоке зданий (unit.script:2140-2589) не вызывается ни разу,
    /// поэтому `protection[*] = 0` всегда. Ненулевой у русской башни (5,
    /// unit.script:2245) и украинского частокола (95, unit.script:2299);
    /// остальным его дают апгрейды академии (country.script:3518, 3538).
    #[serde(default)]
    pub shield: i32,
    /// `objprop.material`: у зданий `gc_obj_material_building = 2`
    /// (unit.script:463), у деревянной стены `woodwall = 6`
    /// (unit.script:2293). От него зависит, кто вообще может по зданию бить.
    #[serde(default = "default_material_building")]
    pub material: u8,
    /// `objprop.kmask` — по каким материалам бьёт САМО здание (башня:
    /// unit.script:2233). 0 — здание не стреляет ни по кому.
    #[serde(default)]
    pub kmask: u32,
    /// `objprop.bslowdeath` — здание с `hp <= gc_BuildingSlowDeathHP = 1999`
    /// догорает само (bld/nothing.inc:456-470). True у всех зданий по
    /// умолчанию (unit.script:467) и явно выключен у стен, шахт и `mis*`.
    #[serde(default = "default_true")]
    pub bslowdeath: bool,
    /// `objprop.bgate` — ворота (unit.script:2281). Ворота — не стена в
    /// смысле проходимости: их проём переключается кнопкой,
    /// `_misc_OpenCloseGates` (miscext2.script:1637-1777).
    #[serde(default)]
    pub bgate: bool,
    /// Номер вариации ворот 14..17 (`wallvariation`, misc.script:4062-4075) —
    /// от него зависит прямоугольник проёма ([`gate_passage`]). 0 — вариация
    /// неизвестна: наш справочник зданий приходит из `extracted/buildings.ron`,
    /// где ворота лежат одним sid `<com>sga` без вариаций, потому что игра
    /// возит их отдельными `.prop` (`eursga_14.prop` … `_17.prop`). Открытый
    /// пункт конвейера данных — `docs/design/ya2-damage.md` §6.
    #[serde(default)]
    pub gate_variation: u8,
    /// Оружие здания (башня, блокгауз, порт-с-пушкой). `None` — здание не
    /// стреляет.
    #[serde(default)]
    pub weapon: Option<crate::class::WeaponClass>,
    /// `objprop.searchradius` в мировых единицах — радиус автопоиска цели
    /// (`bld/nothing.inc:426-436`; башня 1400 px = 26.25 тайла,
    /// unit.script:2234). 0 — здание цели не ищет.
    #[serde(default)]
    pub search_radius: Fx,
    /// `objprop.bcapture` здания — шестой аргумент `SetObjBuildingProperties`
    /// (unit.script:503) либо первый у `SetObjBuildingBaseSettings`
    /// (unit.script:461-476): здание МЕНЯЕТ ВЛАДЕЛЬЦА вместо разрушения.
    /// Недострой при этом захватывается независимо от флага
    /// (`units/building.inc/nothing.inc:298-304`) — см. [`crate::capture`].
    #[serde(default)]
    pub bcapture: bool,
    /// `objprop.score` — аргумент `SetObjBuildingBaseSettings`
    /// (unit.script:461-476), у нас приезжает полем [`data::BuildingSpec`].
    /// Очки игрока считаются по нему так же, как по юнитскому
    /// [`crate::UnitClass::score`] (см. [`crate::stats`]), но ТОЛЬКО у
    /// достроенного здания: гейт `bbuilt` (unit.script:3798, 3884).
    #[serde(default)]
    pub score: i64,
    /// `objprop.consume[res]` — СОДЕРЖАНИЕ ДОСТРОЕННОГО здания
    /// (`_unit_AddObjToPlayerCounters`, unit.script:3809-3810; у зданий
    /// `bnohungry = True`, поэтому еды они не едят — только собственный
    /// `consume`). Ненулевой у башен (`consume[gold] = 500`, unit.script:2235),
    /// порта (250, :2166), каменных стен (`consume[stone]` 250/200/150,
    /// :2262-2276) и украинского частокола (`consume[wood]` 32/40, :2294-2296).
    /// Индекс — НАШ (food = 0), ключи `extra` — в нумерации скрипта. Оттоком
    /// занимается [`crate::upkeep`].
    #[serde(default)]
    pub consume: [i64; NUM_RESOURCES],
    /// `directionupproperty.DefaultRollAngle` — угол крена здания, градусы,
    /// знаковый (`docs/spec/object-direction.md`). Здание НИКОГДА не
    /// доворачивается: угол целиком задан `.prop` и одинаков у всех экземпляров
    /// нации (все ратуши Австрии развёрнуты на 45°, Баварии — на 225° и т.д.).
    /// Часть состояния мира (справочник классов в снапшоте), поэтому бампит
    /// `REPLAY_VERSION`, хотя и не меняется в ходе партии.
    ///
    /// В ядре величина ни на что не влияет — маска и точки выхода уже в мировых
    /// осях (спека §3.5, §6.5). Хранится ради КЛИЕНТА (разворот меша, yaw) и
    /// ради того, чтобы направление было чистой функцией класса, а не считалось
    /// заново на каждом узле. Вектор направления — [`BuildingClass::direction`].
    #[serde(default)]
    pub roll_deg: i32,
    /// `objprop.bartprepare` У ЗДАНИЯ — доступен приказ «Обстрел местности»
    /// (кирпич N-K84). Тот же флаг, что у [`crate::class::UnitClass::bartprepare`],
    /// и тот же единственный гейт `_player_OrderUnitsToAttackPoint`
    /// (`data/scripts/lib/player.script:2456`): гейта «не здание» там нет.
    ///
    /// В поставке флаг стои́т у башни любой нации
    /// (`<common>tow`, `data/scripts/lib/unit.script:2240`) и у ОДНОГО порта —
    /// португальского (`<common>por` внутри `if (commonpor)`, `:2171`): ствол
    /// порту даётся только при `commonpor` (`:2156-2163`). В
    /// `extracted/buildings.ron` это `porpor` и `*tow` всех наций.
    #[serde(default)]
    pub bartprepare: bool,
    /// ВЫСОТА короба коллизии здания: `[miny, maxy]` мировых единиц от земли,
    /// секция `collisionmeshproperty` его `.prop` (`turbar.prop:63`, `:66` —
    /// `Y 0.00…1.80`; данные едут полем `data::BuildingSpec::aabb`).
    ///
    /// Нужна «пробою» снаряда ([`crate::impact`], кирпич N-K142): пологое ядро
    /// (`angle 10°`, `weapon.script:324`) на дистанции боя идёт НИЖЕ 1.8 и в
    /// стену на пути втыкается, бомба мортиры (`angle 70°`, `:328-329`) над
    /// ней проходит и падает за ней. Без высоты эти два случая не различить —
    /// долг, названный в `docs/design/m4-explosions.md` §2 п. 1 и п. 8.
    ///
    /// Для коллизий план короба в мировых осях даёт маска занятости
    /// ([`Footprint`]), а `.prop` задаёт X/Z в осях модели, повёрнутых на
    /// [`Self::roll_deg`] (у `turbar` короб `3.15×4.30` при крене 135° даёт по
    /// осям мира ромб ≈ `5.3×5.3` — это и есть маска `12×11` полуклеток).
    /// То же решение, что у [`crate::ray`] п. 2.
    ///
    /// Умолчание — куб шаблона `refbuilding.prop:87`, `:92` (`Y −0.5…0.5`):
    /// так живут 17 из 369 `.prop` зданий, у которых своей секции нет.
    #[serde(default = "default_aabb_y")]
    pub aabb_y: [Fx; 2],
    /// Центр XZ короба в локальных осях объекта до поворота. Нужен для
    /// прицеливания по зданию (weapon.script:690–701), см. turbar.prop:62–67.
    #[serde(default)]
    pub aabb_center: V2,
}

/// `Y` короба шаблона зданий `refbuilding.prop:87`, `:92` — `−0.5…0.5`.
pub fn default_aabb_y() -> [Fx; 2] {
    [-Fx::ONE / 2, Fx::ONE / 2]
}

fn default_material_building() -> u8 {
    crate::class::MATERIAL_BUILDING
}

fn default_true() -> bool {
    true
}

/// Полуклетки ПРОЁМА ворот вариации 14..17 — смещения от якоря здания.
///
/// Транскрипция `_misc_OpenCloseGates` (miscext2.script:1637-1765): для
/// вариации `gate` берётся прямоугольник `cols × rows` полутайлов от угла
/// `(posx + shiftx, posz + shiftz)` с шагом 0.5, и в каждой клетке маска
/// говорит `1` — «закрыто» (`gc_collisiontag_wall`), `0` — «открыто»
/// (стереть), `2` — «не трогать» (столб, он и так в статической маске
/// `.prop`). Проём — ровно те клетки, где закрытая маска даёт `1`.
///
/// Смещения переведены из мировых в полуклетки: `j/2 + shiftx` → `j + 2·shiftx`.
///
/// * 14 (вдоль X): `cols = 6, rows = 2, shift = (-1.5, -0.5)`,
///   закрытая маска `211112` × 2 (miscext2.script:1643-1644, 1719-1724);
/// * 15 (вдоль Z): `cols = 2, rows = 6, shift = (-0.5, -1.5)`,
///   закрытая маска `22/11/11/11/11/22` (:1652-1658, 1726-1731);
/// * 16 и 17 — диагональные, маски `:1669-1677` и `:1686-1692`.
pub fn gate_passage(variation: u8) -> Vec<(i32, i32)> {
    // (cols, rows, shiftx·2, shiftz·2, строки закрытой маски)
    let (cols, rows, sx, sz, mask): (i32, i32, i32, i32, &[&str]) = match variation {
        14 => (6, 2, -3, -1, &["211112", "211112"]),
        15 => (2, 6, -1, -3, &["22", "11", "11", "11", "11", "22"]),
        16 => (
            8,
            8,
            -4,
            -4,
            &[
                "00000100", "00000110", "00001111", "00011110", "01111000", "11110000", "01110000",
                "00100000",
            ],
        ),
        17 => (
            6,
            6,
            -3,
            -3,
            &["000000", "011000", "011100", "001110", "000111", "000010"],
        ),
        _ => return Vec::new(),
    };
    let mut cells = Vec::new();
    for (i, row) in mask.iter().enumerate().take(rows as usize) {
        for (j, c) in row.bytes().enumerate().take(cols as usize) {
            if c == b'1' {
                cells.push((j as i32 + sx, i as i32 + sz));
            }
        }
    }
    cells
}

/// `directionupproperty.DefaultRollAngle` сегмента стены/ворот по номеру
/// вариации `wallvariation` (1..17), градусы (знаковый).
///
/// У обычного здания направление — чистая функция КЛАССА
/// ([`BuildingClass::roll_deg`] из его `.prop`), но стена приезжает в справочник
/// ОДНИМ sid (`eurswa`), а игра держит каждую вариацию отдельным файлом
/// `eurswa_NN.prop`/`eursga_NN.prop` со своим `DefaultRollAngle`. Поэтому угол
/// сегмента задаёт не класс, а вариация экземпляра
/// (`docs/spec/object-direction.md` §3.4, §7.7; `docs/spec/walls.md` §5.2).
///
/// Таблица — прямая транскрипция секции `directionupproperty` файлов игры,
/// сверена grep'ом (планка data, допуск ноль): `eurswa_01.prop:54` = 90,
/// `_02` = 0, `_04` = 90, `_05`(башня) = 0, `_06` = 270, `_07` = 180,
/// `_09` = 90, `_10` = 90, `_11` = 180, `_13` = 270; ворота
/// `eursga_14.prop:55` = 90, `_15` = 0, `_16` = −45, `_17` = 45. Вариации,
/// дающие 0 (`02/03/05/08/12/15`), в таблице для полноты. `0` — не сегмент.
pub fn wall_variation_roll(variation: u8) -> i32 {
    match variation {
        1 => 90,
        4 => 90,
        9 => 90,
        10 => 90,
        14 => 90,
        6 => 270,
        13 => 270,
        7 => 180,
        11 => 180,
        16 => -45,
        17 => 45,
        // 2, 3, 5 (башня), 8, 12, 15 — DefaultRollAngle 0; 0 — не сегмент.
        _ => 0,
    }
}

impl BuildingClass {
    /// Таблица конкретного производителя. Для классов с единой таблицей
    /// и тестовых верфей без справочника используется `produces`.
    pub fn production_for(&self, cid: u8) -> &[ProduceEntry] {
        if self.port_rosters.is_empty() {
            return &self.produces;
        }
        self.port_rosters.get(&cid).map_or(&[], Vec::as_slice)
    }

    /// Нация здания при создании (building.inc/initial.inc:168–190).
    pub(crate) fn initial_cid(&self, cid: u8) -> u8 {
        if let Some(variant) = self.cid {
            return variant;
        }
        // Если чужая верфь поставлена принудительно, берётся последняя
        // нация с таким sid (country.script:4045–4060, break только по j).
        if self.port_rosters.contains_key(&cid) {
            return cid;
        }
        self.port_rosters.keys().next_back().copied().unwrap_or(cid)
    }

    /// Класс-заглушка для тестов и сценариев.
    pub fn simple(sid: &str, maxhp: i32, footprint: Footprint) -> BuildingClass {
        let builder_points = calc_builder_points(&footprint);
        BuildingClass {
            sid: sid.into(),
            cid: None,
            maxhp,
            price: [0; NUM_RESOURCES],
            protection: [0; NUM_KINDS],
            footprint,
            build_ticks: 0,
            buildtime: 0,
            cost_percent: crate::production::COST_PERCENT_BASE,
            builder_points,
            wall_builder_points: Default::default(),
            gate_footprints: Default::default(),
            usage: 0,
            resource_base: [false; NUM_RESOURCES],
            clearance: CLEARANCE_DEFAULT,
            produces: Vec::new(),
            port_rosters: Default::default(),
            exit_point: V2::ZERO,
            exit_point_prev: None,
            exit_points: Vec::new(),
            // У заглушки данных `objcustom.cfg` нет: точку сдачи считает
            // контур (см. [`Self::resource_point`]).
            resource_point: None,
            aabb_y: default_aabb_y(),
            aabb_center: V2::ZERO,
            bwall: false,
            bmarket: false,
            unit_lock: 0,
            requirements: Vec::new(),
            artdepo: [0; crate::access::NUM_ARTILLERY_TYPES],
            farm: 0,
            peasant_absorber: 0,
            produce: [0; NUM_RESOURCES],
            exit_delay_ticks: 0,
            shield: 0,
            material: crate::class::MATERIAL_BUILDING,
            kmask: 0,
            // У ЗАГЛУШКИ догорание выключено намеренно, хотя у настоящих
            // зданий `bslowdeath = True` по умолчанию (unit.script:467):
            // порог `gc_BuildingSlowDeathHP = 1999` абсолютный, а у заглушек
            // тестов и сценариев maxhp занижен — иначе они начинали бы
            // догорать с первого тика, ещё не получив ни одного удара.
            // Настоящие классы берут флаг из спека (`classgen`).
            bslowdeath: false,
            bgate: false,
            gate_variation: 0,
            weapon: None,
            search_radius: Fx::ZERO,
            // Заглушка не захватывается: `bcapture` у зданий приходит из
            // аргумента `SetObjBuildingBaseSettings` (unit.script:461-476), и
            // у половины построек он False. Настоящие классы берут его из
            // спека (`classgen::convert_building`).
            bcapture: false,
            // Заглушка очков не приносит: `score` настоящих зданий приходит
            // из спека (`classgen::convert_building`).
            score: 0,
            // Заглушка содержания не требует: `consume` настоящих зданий
            // приходит из спека (`classgen::convert_building`).
            consume: [0; NUM_RESOURCES],
            // Заглушка не развёрнута (0° = смотрит на +X); настоящий угол
            // приходит из `.prop` через спек (`classgen::convert_building`).
            roll_deg: 0,
            // Заглушке приказ обстрела недоступен: `bartprepare` настоящих
            // зданий приходит из спека (`classgen::convert_building`).
            bartprepare: false,
        }
    }

    /// Направление здания — единичный вектор из [`BuildingClass::roll_deg`]
    /// ([`crate::rotate::dir_from_roll`]). Тот же смысл, что у [`crate::Unit::facing`]
    /// (`sim.object-direction`, §3.1): «куда смотрит объект» в наших осях
    /// `(x, y=игровой Z)`. У юнита он меняется движением, у здания — константа
    /// класса.
    pub fn direction(&self) -> V2 {
        crate::rotate::dir_from_roll(self.roll_deg)
    }

    /// `_unit_CanKill` (unit.script:193-198) глазами здания.
    pub fn can_kill(&self, target_material: u8) -> bool {
        self.kmask & crate::class::mmask(target_material) != 0
    }

    /// Стена или ворота: `usage ∈ {hardwall, weakwall}` (dmscript.global:319-320)
    /// — именно по usage работает цепная смерть `_misc_DoWallDamage`
    /// (miscext2.script:243-244), а не по `bwall`.
    pub fn is_wall_usage(&self) -> bool {
        self.usage == USAGE_HARDWALL || self.usage == USAGE_WEAKWALL
    }

    /// Стена — по `objprop.bwall`, а не по usage (см. [`BuildingClass::bwall`]).
    pub fn is_wall(&self) -> bool {
        self.bwall
    }

    /// Физическая маска у ворот определяется именем объекта с вариацией
    /// (`eursga_14.prop:31-34`), запасной вариант — базовый sid.
    pub fn footprint_for_variation(&self, variation: u8) -> &Footprint {
        self.gate_footprints
            .get(&variation)
            .unwrap_or(&self.footprint)
    }

    /// `objprop.bcansetrally` — можно ли этому зданию поставить точку сбора
    /// (`CanSetRallyPointByObjBase`, unit.script:583-591; присваивание —
    /// `unit.script:2643`):
    ///
    /// ```text
    /// Result := (objprop.peasantabsorber > 0);
    /// if (not Result) and objprop.bbuilding and (objprop.usage <> mill) then
    ///    Result := (fixedproduceInd >= 0);
    /// ```
    ///
    /// То есть шахта (вмещает крестьян) — ВСЕГДА, а прочие здания — только
    /// если нация даёт им строку найма и это не мельница. Обратите внимание:
    /// исключение мельницы стоит только во ВТОРОЙ ветке, поэтому шахта с
    /// `usage = mill` (такой в игре нет) точку сбора всё равно имела бы.
    /// `bbuilding` у нас тождественно истинно: в [`BuildingClass`] живут одни
    /// здания.
    ///
    /// Флаг — гейт двух вещей: команды «поставить точку сбора»
    /// (`_unit_SetRallyPoint(..., checkFlag = True)`, onmousedown.inc:14,
    /// unit.script:11755) и флажка `misc/rallypoint` над зданием
    /// (showrallypoints.inc:22).
    pub fn can_set_rally(&self) -> bool {
        self.peasant_absorber > 0
            || (self.usage != crate::field::USAGE_MILL && !self.produces.is_empty())
    }

    /// Доля прогресса за один удар молотком:
    /// `gc_buildtime_progressperhit / objbase.buildtime`
    /// (onaclanimationreachedconstruct.inc:27). Обе величины двоично точны:
    /// `gc_buildtime_progressperhit = 10 * 0.03125 * 1.15 = 23/64`
    /// (dmscript.global:179-182), `objbase.buildtime = arg * 5/16`
    /// (misc.script:478-482) ⇒ delta = 23 / (20 * arg). При `buildtime = 0`
    /// оригинал берёт delta = 1 (там же:29-31) — здание достраивается разом.
    pub fn hit_progress(&self) -> Fx {
        if self.buildtime == 0 {
            return Fx::ONE;
        }
        Fx::from_num(23) / Fx::from_num(20 * self.buildtime as i64)
    }

    /// HP за один удар: `round(objbase.maxhp * delta)`
    /// (onaclanimationreachedconstruct.inc:34). `round` в Delphi —
    /// банковское (половина к чётному).
    pub fn hit_hp(&self) -> i32 {
        if self.buildtime == 0 {
            return self.maxhp;
        }
        let hp = round_half_even(i64::from(self.maxhp) * 23, 20 * i64::from(self.buildtime));
        hp.clamp(0, i32::MAX as i64) as i32
    }
}

/// Банковское округление `num/den` (Delphi `round`): половина — к чётному.
/// `den > 0`, `num >= 0` — иначе поведение не определено (у нас обе величины
/// приходят из положительных статов).
fn round_half_even(num: i64, den: i64) -> i64 {
    debug_assert!(den > 0 && num >= 0);
    let q = num / den;
    let r2 = 2 * (num % den);
    if r2 > den || (r2 == den && q % 2 == 1) {
        q + 1
    } else {
        q
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BuildingId {
    pub index: u32,
    pub generation: u32,
}

/// Экземпляр здания. Позиция хранится ЦЕЛОЙ (якорная полутайловая клетка) —
/// снап оригинала делает её точной, а целые координаты не зависят от
/// округлений fixed-point.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Building {
    pub generation: u32,
    pub alive: bool,
    pub owner: u8,
    /// `TObj.cid` (unit.script:2683). Захват меняет `pl`, сохраняя
    /// нацию здания (miscext.script:894–959, 973–974).
    pub cid: u8,
    /// Индекс в `World::building_classes`.
    pub class: u16,
    /// Якорная клетка полутайловой сетки (см. док модуля).
    pub anchor: (i32, i32),
    pub hp: i32,
    /// Стройка завершена. Недострой в оригинале начинается с hp = 10
    /// (player.script:1492-1499) и добирает HP «ударами» строителей.
    pub built: bool,
    /// `obj.buildprogress` 0..1 — ХРАПОВИК: максимум из суммы дельт ударов и
    /// `hp / maxhp`, никогда не убывает (`_unit_ControlBuildProgress`,
    /// unit.script:6583-6590). Из него считается визуальная стадия недостроя.
    pub build_progress: Fx,
    /// Очередь найма: до [`crate::production::MAX_ORDERS`] приказов
    /// (`TObj.orders`, dmscript.global:113). Тикает только слот 0
    /// (doprogressorders.inc:120).
    pub orders: Vec<crate::production::ProduceOrder>,
    /// Точка сбора: куда идёт свежий юнит. При постройке = точка выхода
    /// (initial.inc:207-232), дальше её двигает игрок
    /// (`_unit_SetRallyPoint`, unit.script:11750-11776).
    pub rally: V2,
    /// `TObj.rallytmpx/rallytmpy` (dmscript.global:1734-1735) — ВРЕМЕННАЯ
    /// точка сбора, и именно она, а не [`Self::rally`], служит целью
    /// выходящему юниту (`_unit_GetBuildingExitData`, unit.script:4280-4281).
    ///
    /// Равна `rally` в момент постройки (initial.inc:230-231) и в момент
    /// приказа игрока (readrally.inc:31-32), а дальше здание само сдвигает её
    /// раз в 31 тик — [`crate::rally`]. Без этого поля вся очередь найма
    /// приходит в одну и ту же точку и встаёт друг в друга.
    #[serde(default)]
    pub rally_tmp: V2,
    /// `arg_obj.progresstick` — счётчик тактов стейт-машины САМОГО объекта.
    /// Нужен там, где оригинал разносит дорогую работу по тактам
    /// (`progresstick mod N`); у нас — период пересчёта [`Self::rally_tmp`]
    /// ([`crate::rally::RALLY_TICK`], building.inc/nothing.inc:441).
    ///
    /// Такт здания — 33 мс (`refbuilding.prop:171`), у трёх шахт 25 мс
    /// (`eurcoa.prop:46`), а НЕ тик мира; пересчёт в наши тики —
    /// [`crate::cadence`]. При рождении — `floor(RandomExt*32)` ∈ [0,31]
    /// (`unit.script:2707`), поэтому здания, поставленные в один тик, ловят
    /// `mod 31` в разные.
    #[serde(default)]
    pub progress_tick: u32,
    /// Накопитель такта здания в МИЛЛИСЕКУНДАХ — тот же механизм, что
    /// [`crate::world::Unit::sm_acc`]: 50 мс тика мира против 33/25 мс такта
    /// объекта. При рождении ноль (спека `object-state-cadence.md` §15.7).
    #[serde(default)]
    pub sm_acc: u16,
    /// Сколько тактов стейт-машины здание делает В ЭТОМ тике мира: 1 или 2
    /// (33 мс), у шахты всегда 2 (25 мс). Выставляет [`crate::cadence::run`].
    #[serde(default)]
    pub sm_ticks: u8,
    /// `TObj.brally` — «точку сбора СТАВИЛ игрок». Рождается `false`
    /// (`_unit_InitObj`, unit.script:2697) и взводится единственным местом —
    /// `_unit_SetRallyPoint` (unit.script:11757).
    ///
    /// Это не то же самое, что `rally != exit_point`: флаг — состояние, а не
    /// производная, и у него есть МЕХАНИКА. Оригинал читает его как
    /// `bCheckRes` при рождении юнита (player.script:3505,
    /// building.inc/doprogressorders.inc:364): только у здания с поставленной
    /// точкой новорождённый КРЕСТЬЯНИН ищет у неё ресурс и сразу уходит
    /// добывать ([`crate::production`]). Клиент по тому же флагу рисует
    /// флажок точки сбора (showrallypoints.inc:22).
    #[serde(default)]
    pub rally_set: bool,
    /// Кто СИДИТ ВНУТРИ (шахта): `gc_argunit_inside` оригинала — список
    /// хэндлов в аргументе объекта (unit.script:3068-3070). Порядок — порядок
    /// входа: наружу выпускается элемент 0 (unit.script:12179).
    #[serde(default)]
    pub inside: Vec<crate::world::UnitId>,
    /// `TObj.individual.addpeasantabsorber` — прибавка вместимости от
    /// индивидуальных апгрейдов шахты (player.script:1962).
    #[serde(default)]
    pub add_peasant_absorber: u32,
    /// `TObj.individual.addtransport` — прибавка мест под груз от
    /// индивидуального апгрейда парома (`gc_upg_type_single_inside`,
    /// player.script:1953; чтение — unit.script:5567). База 0
    /// (unit.script:2731).
    #[serde(default)]
    pub add_transport: u32,
    /// `TObj.individual.attackrate` — множитель паузы между выстрелами этого
    /// объекта (`gc_upg_type_single_attpauseperc`, player.script:1971;
    /// применение — `attpause := attpause*individual.attackrate`,
    /// unit.script:10761). База 1 (unit.script:2729), апгрейд башни
    /// прибавляет `value/100` — то есть отрицательное значение УСКОРЯЕТ.
    #[serde(default = "crate::player::fx_one_pub")]
    pub attack_rate: crate::fx::Fx,
    /// `TObj.individual.upglevel` — сколько индивидуальных апгрейдов сделано;
    /// следующий доступен при `upgrade.level = upglevel + 2`
    /// (unit.script:10269, player.script:1961).
    #[serde(default)]
    pub upg_level: u16,
    /// Остаток приказа `gc_obj_order_type_exitunits`: сколько ещё выпустить
    /// (unit.script:12173-12188).
    #[serde(default)]
    pub exit_amount: u16,
    /// `TObj.exitDelay` — тиков до следующего выпуска (unit.script:12171, 12181).
    #[serde(default)]
    pub exit_delay: u16,
    /// Приказ `gc_obj_order_type_performupgrade` (dmscript.global:641):
    /// апгрейд, который постройка сейчас делает. Прогресс живёт в приказе,
    /// поэтому отмена его теряет — см. [`crate::upgrade`].
    #[serde(default)]
    pub upgrade: Option<crate::upgrade::UpgradeOrder>,
    /// `TObj.attackdelay` в тиках (`bld/nothing.inc:330-331`).
    #[serde(default)]
    pub cooldown: u16,
    /// Боевая цель здания (башня): приказ `attackobj`, который ставит
    /// `_unit_DoSearchVictim` (`bld/nothing.inc:426-436`).
    #[serde(default)]
    pub chase: Option<crate::world::Target>,
    /// Приказ `gc_obj_order_type_attackpoint` (dmscript.global:636) У ЗДАНИЯ —
    /// точка, по которой оно бьёт (кирпич N-K84).
    ///
    /// Приказ этот у зданий не выдумка: `objprop.bartprepare` стои́т и у башни
    /// `<common>tow` (`data/scripts/lib/unit.script:2240`), и у португальского
    /// порта `<common>por` (`:2171`), а `_player_OrderUnitsToAttackPoint`
    /// (`data/scripts/lib/player.script:2447-2481`) гейта «не здание» не имеет
    /// вовсе. Исполняет его та же `_unit_BuildingTryAttack`, что и обычную
    /// атаку, ветка `bpoint = True`
    /// (`data/scripts/units/building.inc/doprogressorders.inc:398-403`).
    ///
    /// У оригинала это слот 0 ОБЩЕЙ очереди приказов здания (той же, в которой
    /// стои́т найм и апгрейд), у нас — отдельное поле: наём (`orders`), апгрейд
    /// (`upgrade`) и выпуск (`exit_amount`) уже разнесены по своим полям. Цена
    /// разнесения названа в `docs/design/nk84-building-attack-point.md` §5.
    #[serde(default)]
    pub attack_point: Option<V2>,
    /// `TObj.bsearchenemy` ЗДАНИЯ — кнопки «Атаковать»/«Не атаковать» ряда
    /// управления башни (`unit|enableattack` (4,2), `unit|disableattack` (5,2),
    /// `showunitcontrol.inc:1710-1727`; кирпич N-K112). Рождается истинным
    /// (`obj.bsearchenemy := True` в `_unit_InitObj`, unit.script:2693),
    /// пишется `_unit_ListSetSearchEnemy` по списку выделенных объектов
    /// (`unit.script:10531-10561`, `TObj(pobj).bsearchenemy := bState`).
    /// Проверяется при поиске цели (`units/building.inc/nothing.inc:426`)
    /// и исполнении приказа атаки (`unit.script:8468,8574–8580`).
    #[serde(default = "default_true")]
    pub search_enemy: bool,
    /// Ворота открыты. Начальное состояние — ЗАКРЫТО: `initial.inc:287`
    /// зовёт `_misc_OpenCloseGates(myHnd, False, true)` при рождении объекта.
    #[serde(default)]
    pub gate_open: bool,
    /// `obj.wallvariation` (dmscript.global:1754) — номер из ИМЕНИ объекта
    /// (`eurswa_07` → 7, `_misc_GetWallVariationByName`, misc.script:4062-4075);
    /// 0 = «не стена или имя не распознано». У нас справочник ключуется голым
    /// sid (`eurswa`), а вариацию знает клетка кластера, поэтому поле живёт у
    /// ЭКЗЕМПЛЯРА и ставится при постановке сегмента ([`crate::wall`]).
    /// Клиент берёт по нему меш `<sid>_NN`, ядро — проём ворот
    /// ([`gate_passage`]) и точки строителя (`wallcustom.cfg`).
    #[serde(default)]
    pub variation: u8,
    /// `TObj.uniqrnd` — константа экземпляра (`unit.script:2726`): сила
    /// критического выстрела здания и фаза проверки захвата.
    #[serde(default)]
    pub uniqrnd: Fx,
    /// Тиков до следующей проверки захвата (`TObj.lasttimecheckcapture`,
    /// `units/building.inc/nothing.inc:300-304`, `:313-315`). Период у здания
    /// ВСЕГДА общий — `gc_unit_TimeCheckCapture` 1.875 с плюс фаза `uniqrnd`.
    #[serde(default)]
    pub capture_timer: u16,
    /// `TObj.kill` (dmscript.global:1720) — личный счётчик фрагов, тот же
    /// самый, что у юнита ([`crate::world::Unit::kills`]): в оригинале здание и
    /// юнит — один `TObj`, и `_misc_DoDamage` не различает их в инкременте
    /// (miscext2.script:463). Значит башня копит фраги наравне со стрелком, и
    /// панель выделения суммирует её тоже (`showunitcontrol.inc:386` идёт по
    /// `gSelectedObjects`, где здания лежат вместе с юнитами).
    #[serde(default)]
    pub kills: u16,
}

impl Building {
    /// Мировая позиция якоря — центр полутайловой клетки.
    pub fn pos(&self) -> V2 {
        half_cell_center(self.anchor.0, self.anchor.1)
    }

    /// Направление ЭКЗЕМПЛЯРА — единичный вектор крена в наших осях
    /// `(x, y = игровой Z)`, тот же смысл, что у [`crate::Unit::facing`].
    ///
    /// У обычного здания это направление класса ([`BuildingClass::direction`],
    /// угол из `.prop` одинаков у всех экземпляров нации). У сегмента стены и
    /// ворот угол задаёт ВАРИАЦИЯ ([`Building::variation`]), а не базовый класс
    /// (`sim.object-direction` §3.4). Клиент берёт по этому вектору разворот
    /// меша сегмента (`crates/client/src/buildings.rs::building_rotation` —
    /// клиентская половина Ядро-3). В самом ядре величина ни на что не влияет
    /// (маска и точки выхода уже в мировых осях).
    pub fn direction(&self, class: &BuildingClass) -> V2 {
        if class.is_wall_usage() && self.variation != 0 {
            crate::rotate::dir_from_roll(wall_variation_roll(self.variation))
        } else {
            class.direction()
        }
    }

    /// «Выровненная» позиция `_unit_GetAlignedPosition` (unit.script:8586-8607):
    /// `Floor(pos*2)/2` плюс четверть, только если сторона маски НЕЧЁТНАЯ.
    /// Именно от неё отсчитываются точки строителя, поэтому она отличается от
    /// [`Building::pos`] на четверть по чётным осям.
    ///
    /// Ветка ОТРАЖЁННОЙ маски (`-0.25` вместо `+0.25`, unit.script:8595-8596)
    /// не переносится: `Reflect = False` в шаблоне `ref/refbuilding.prop:38-71`
    /// и ни один building-`.prop` его не переопределяет.
    pub fn aligned_pos(&self, class: &BuildingClass) -> V2 {
        let q = Fx::ONE / 4;
        let half = Fx::ONE / 2;
        let base = V2::new(
            Fx::from_num(self.anchor.0) * half,
            Fx::from_num(self.anchor.1) * half,
        );
        let footprint = class.footprint_for_variation(self.wall_variation(class));
        V2::new(
            base.x + if footprint.w % 2 == 1 { q } else { Fx::ZERO },
            base.y + if footprint.h % 2 == 1 { q } else { Fx::ZERO },
        )
    }

    /// Номер вариации экземпляра или явно заданный вариант класса ворот.
    pub fn wall_variation(&self, class: &BuildingClass) -> u8 {
        if self.variation != 0 {
            self.variation
        } else {
            class.gate_variation
        }
    }

    /// Таблица `bwall` в `_unit_OrderBuild` и `_unit_GetFreeBuilderPoint`
    /// (unit.script:8629-8649, 9280-9310). При известном справочнике вариация
    /// без записи не имеет ни одной точки, включая индекс 0.
    pub fn custom_wall_points<'a>(&self, class: &'a BuildingClass) -> Option<&'a [V2]> {
        if class.wall_builder_points.is_empty() || !(class.bwall || class.bgate) {
            return None;
        }
        let variation = self.wall_variation(class);
        Some(
            class
                .wall_builder_points
                .get(&variation)
                .map_or(&[], Vec::as_slice),
        )
    }

    /// Локальные смещения строителя в порядке файла или расчёта контура.
    pub fn builder_offsets<'a>(&self, class: &'a BuildingClass) -> &'a [V2] {
        self.custom_wall_points(class)
            .unwrap_or(&class.builder_points)
    }

    /// Мировая позиция точки строителя `i` (None — индекс вне диапазона).
    pub fn builder_point(&self, class: &BuildingClass, i: usize) -> Option<V2> {
        self.builder_offsets(class)
            .get(i)
            .map(|p| self.aligned_pos(class) + *p)
    }

    /// Визуальная стадия недостроя: `floor(buildprogress*4)`, клип 0..3
    /// (unit.script:6594-6603). У готового здания смысла не имеет.
    pub fn build_stage(&self) -> u8 {
        let s = (self.build_progress * Fx::from_num(4))
            .floor()
            .to_num::<i64>();
        s.clamp(0, 3) as u8
    }

    /// Номер меша корпуса `<sid>N` для недостроя: 1..4 у обычного здания,
    /// 1..2 у стены (`stage := 1 + stage div 3`,
    /// units/building.inc/ontagstates.inc:240-251). Клиент берёт `<sid>N.mesh`
    /// и «леса» `<sid>Na.mesh`; готовое здание рисуется `<sid>.mesh`.
    pub fn mesh_stage(&self, class: &BuildingClass) -> u8 {
        let stage = self.build_stage();
        if class.is_wall() {
            1 + stage / 3
        } else {
            1 + stage
        }
    }
}

// Адресация полутайловой решётки живёт в [`crate::map`] — она свойство карты,
// а не зданий. Дискретизация якоря здесь та же, что в снапе редактора
// (`floor(px*2)/2+0.25`, gui/menu.inc/onmousedown.inc:244-247), поэтому
// реэкспорт, а не своя копия.
pub use crate::map::{half_cell_center, half_cell_of, tile_of_half};

/// Почему постановка здания отклонена (детерминированно и без частичных
/// эффектов — как отказ оригинала).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceError {
    /// Класс/владелец вне диапазона.
    BadClass,
    /// Футпринт (или его запас) вышел за карту.
    OutOfMap,
    /// Полуклетка футпринта непроходима (рельеф) либо уже занята зданием.
    Blocked,
    /// Перепад высот под футпринтом больше `cHeightDelta = 0.275`
    /// (misc.script:4645, 4982-4996) — на склоне не строят.
    TooSteep,
    /// Слишком близко объект ресурса: камень (`envRad+0.45`), еда
    /// (`envRad+0.5`) или месторождение (`mineRad = 3.24`) —
    /// `_misc_CanPlaceBuilding`, misc.script:5002-5037.
    ResourceInWay,
    /// Не хватает ресурсов.
    NoResources,
    /// Запрет постройки по требованиям или unitlock (player.script:326-449).
    NoAccess,
    /// ВЕРФЬ: вокруг предполагаемого центра не нашлось точки воды
    /// (`_misc_GetPortResourcePoint`, misc.script:4665-4670). Отказ только у
    /// зданий с `usage = gc_obj_usage_port`.
    NoWater,
}

/// Проверка места под футпринт обычного здания (`bwall = false`) —
/// см. [`check_place_bwall`]. Клиентский предпросмотр красит клетки этим же
/// вызовом с футпринтом в одну ячейку.
pub fn check_place(
    map: &Map,
    footprint: &Footprint,
    anchor: (i32, i32),
    clearance: i32,
) -> Result<(), PlaceError> {
    check_place_bwall(map, footprint, anchor, clearance, false)
}

/// Проверка места под футпринт — буквальный перенос главного цикла
/// `_misc_CanPlaceBuilding` при `tries = 0` (misc.script:4946-4996).
///
/// ```text
/// for i := 0 to h-1 do for j := 0 to w-1 do   // порядок маски, row-major
///   if (tries=0) and (клетка вне карты) then begin Result := false; break(MAIN); end
///   else begin
///     if tries=0 then coltag := GetMapCollisionTagInRadius(testX, testY, rad, true);
///     if (tries=0) and (coltag>0) then
///     begin
///       if (not bwall) then begin Result := false; break(MAIN); end;   // :4974-4980
///     end
///     else
///     if (tries=0) then                                                 // :4982-4996
///     begin
///       var height : Float = RayCastHeight(testX, testY);
///       if height<minheight then minheight := height
///       else if height>maxheight then maxheight := height;
///       if ((maxheight-minheight)>cHeightDelta) then begin Result := false; break(MAIN); end;
///     end;
///   end;
/// ```
///
/// Занятость читается из СЛОЯ ЗДАНИЙ карты — ровно как у оригинала:
/// `GetMapCollisionTagInRadius(testX, testY, rad, true) > 0` (misc.script:4973)
/// при `rad = Round(2*colRad)` (misc.script:4651). Отдельного обхода живых
/// зданий больше нет: их футпринты живут в карте.
///
/// # Намеренно скопированная странность (ADR-0011)
///
/// Накопление высот у оригинала идёт через `else`: образец, ставший новым
/// **минимумом**, максимум НЕ обновляет. Часовые — `minheight = 10000`,
/// `maxheight = -10000` (misc.script:4652-4653). Следствия наблюдаемы:
///
/// * если высоты вдоль порядка обхода маски монотонно убывают
///   (`1.0, 0.8, 0.6, 0.4`), `maxheight` так и остаётся `-10000` и проверка не
///   срабатывает НИКОГДА — здание встаёт на склон, который «на глаз» крутой;
/// * на последовательности `1.0, 0.0, 0.1` дельта равна `0.1`, а не `1.0`.
///
/// Игрок это видит как «на этот склон здание почему-то ставится», поэтому по
/// ADR-0011 черта наследуется, а не чинится. Проверка стои́т ВНУТРИ цикла с
/// ранним выходом: из-за этого «слишком круто» побеждает «вылез за карту»,
/// если крутизна обнаружилась на более ранней ячейке маски.
///
/// # `bwall`: включено вместе с блоком стен
///
/// `bwall = (usage = gc_obj_usage_hardwall) or (usage = gc_obj_usage_weakwall)`
/// (misc.script:4656). Для стены занятая клетка НЕ отклоняет место — она молча
/// пропускается, и высота с неё не берётся (`docs/spec/walls.md` §6.1).
///
/// Пакет Ф1 перенёс флаг, но держал его выключенным: послабление неотделимо от
/// блока стен misc.script:4672-4943 (хотя бы одна свободная полуклетка у
/// якоря, зазор `4+margin` полуклеток от чужих зданий, запрет рядом с
/// вражеской стеной, разрешённые направления примыкания — спека §6.2), и без
/// него стену можно было бы поставить на воду и поверх чужого дома. С пакета
/// `sim.walls-build` блок есть ([`crate::wall::wall_block`]), поэтому
/// [`crate::World::check_site_wall`] передаёт сюда `BuildingClass::bwall`
/// как есть. Разбор — `docs/design/walls-build.md` §4.
pub fn check_place_bwall(
    map: &Map,
    footprint: &Footprint,
    anchor: (i32, i32),
    clearance: i32,
    bwall: bool,
) -> Result<(), PlaceError> {
    let half_w = map.half_width();
    let half_h = map.half_height();
    // Часовые оригинала (misc.script:4652-4653).
    let mut min_h = Fx::from_num(10_000);
    let mut max_h = Fx::from_num(-10_000);
    for (hx, hz) in footprint.cells_at(anchor) {
        if hx < 0 || hz < 0 || hx >= half_w || hz >= half_h {
            return Err(PlaceError::OutOfMap);
        }
        if col_tag_in_radius(map, hx, hz, clearance) != TAG_NONE {
            if !bwall {
                return Err(PlaceError::Blocked);
            }
            // Стена: клетка пропущена, высота с неё НЕ семплится.
            continue;
        }
        let h = map.height_at(half_cell_center(hx, hz));
        if h < min_h {
            min_h = h;
        } else if h > max_h {
            max_h = h;
        }
        if max_h - min_h > height_delta() {
            return Err(PlaceError::TooSteep);
        }
    }
    Ok(())
}

/// `GetMapCollisionTagInRadius(x, z, rad, true)` — первый ненулевой тег слоя
/// зданий в квадрате `rad` полуклеток вокруг ячейки, иначе [`TAG_NONE`].
/// Функция встроенная, её форма «радиуса» (квадрат Чебышёва или круг) из
/// скриптов не выводится; берём квадрат — допущение, отмеченное ещё
/// разведкой (`docs/spec/build-by-peasants.md` §7, строка 477 — строка
/// таблицы про `tries=0`, шаг 2).
pub(crate) fn col_tag_in_radius(map: &Map, hx: i32, hz: i32, rad: i32) -> u8 {
    for dz in -rad..=rad {
        for dx in -rad..=rad {
            let (nx, nz) = (hx + dx, hz + dz);
            if map.half_idx(nx, nz).is_none() {
                // Запас за краем карты сам по себе не запрещает постройку —
                // край не «занят», он просто кончился.
                continue;
            }
            let t = map.tag(nx, nz, Layer::Buildings);
            if t != TAG_NONE {
                return t;
            }
        }
    }
    TAG_NONE
}

/// `cHeightDelta = 0.275` (misc.script:4645): предельный перепад высот под
/// футпринтом здания.
pub fn height_delta() -> Fx {
    Fx::from_num(275) / 1000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_offsets_follow_can_place_building_formula() {
        // Ромб мельницы eurmil.prop:46-52 — 5×5, центр в (2,2).
        let rows: Vec<String> = ["00100", "01110", "11111", "01110", "00100"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let f = Footprint::from_mask(&rows);
        assert_eq!((f.w, f.h), (5, 5));
        assert_eq!(f.cells.len(), 1 + 3 + 5 + 3 + 1);
        // (j - w/2, i - h/2) = (2-2, 0-2) = (0, -2) для верхней ячейки
        assert_eq!(f.cells[0], (0, -2));
        // центральная ячейка совпадает с якорем
        assert!(f.cells.contains(&(0, 0)));
        // чётная маска: центр смещён на полклетки (w/2 = 3 при w = 6)
        let even = Footprint::rect(6, 2);
        assert_eq!(even.cells[0], (-3, -1));
        assert_eq!(even.cells.last(), Some(&(2, 0)));
    }

    /// Точки строителя = ⌊длина контура маски в клетках / 2⌋
    /// (`_unit_CalcBuilderPoints` при `gc_BuilderDist = 1.0`,
    /// unit.script:8747-8762). Числа сверены разведчиком по маскам `.prop`
    /// (спека build-by-peasants.md §5.4).
    #[test]
    fn builder_points_follow_mask_contour() {
        let mask = |rows: &[&str]| {
            Footprint::from_mask(&rows.iter().map(|s| s.to_string()).collect::<Vec<_>>())
        };
        // eurmil.prop:46-52 — ромб 5×5, контур 20 клеток → 10 точек
        let mill = mask(&["00100", "01110", "11111", "01110", "00100"]);
        assert_eq!(calc_builder_points(&mill).len(), 10);
        // aushou.prop — 10×7, контур 30 клеток → 15 точек
        let hut = mask(&[
            "0000110000",
            "0001111000",
            "0011111100",
            "0111111111",
            "0011111110",
            "0001111100",
            "0000000000",
        ]);
        assert_eq!(calc_builder_points(&hut).len(), 15);
        // Одна клетка: контур 4 клетки → 2 точки; углы клетки лежат на
        // расстоянии sqrt(2)/4 от центра, плюс сдвиг наружу 0.5.
        let one = calc_builder_points(&Footprint::single());
        assert_eq!(one.len(), 2);
        let want = crate::fx::fx_sqrt(Fx::from_num(2)) / 4 + Fx::ONE / 2;
        for p in &one {
            assert!((p.len() - want).abs() <= Fx::ONE / 500, "len = {}", p.len());
        }
        // Маски нет — 20 точек по кругу радиусом 2.5 (unit.script:9028-9039).
        let empty = Footprint {
            w: 3,
            h: 3,
            cells: Vec::new(),
        };
        let points = calc_builder_points(&empty);
        assert_eq!(points.len(), 20);
        assert_eq!(points[0].len(), Fx::from_num(3));
    }

    /// deltahp = round(maxhp * 23 / (20*buildtime)) — спека §5.2.
    #[test]
    fn hit_hp_matches_reference_buildings() {
        let case = |maxhp: i32, buildtime: u32| {
            let mut c = BuildingClass::simple("x", maxhp, Footprint::single());
            c.buildtime = buildtime;
            c
        };
        assert_eq!(case(4000, 100).hit_hp(), 46); // aushou, unit.script:2403
        assert_eq!(case(10_000, 100).hit_hp(), 115); // eursto, :2206-2207
        assert_eq!(case(20_000, 300).hit_hp(), 77); // eurmil, :2143-2144
        assert_eq!(case(5500, 300).hit_hp(), 21); // ausbla, :2514
        assert_eq!(case(4000, 150).hit_hp(), 31); // auscen, :2371 + :2377
                                                  // buildtime = 0 → delta := 1, здание достраивается одним ударом
        assert_eq!(case(4000, 0).hit_hp(), 4000);
        // банковское округление Delphi: ровно половина идёт к чётному
        assert_eq!(round_half_even(5, 2), 2);
        assert_eq!(round_half_even(7, 2), 4);
        assert_eq!(round_half_even(4, 3), 1);
    }

    #[test]
    fn ragged_or_empty_mask_falls_back_to_single_cell() {
        assert_eq!(Footprint::from_mask(&[]).cells, vec![(0, 0)]);
        let ragged = vec!["11".to_string(), "1".to_string()];
        assert_eq!(Footprint::from_mask(&ragged).cells, vec![(0, 0)]);
        let empty = vec!["000".to_string(), "000".to_string()];
        assert_eq!(Footprint::from_mask(&empty).cells, vec![(0, 0)]);
    }

    #[test]
    fn half_cell_math_round_trips() {
        // центр клетки k — ровно k/2 + 0.25, и он лежит в клетке k
        for k in 0..8 {
            let c = half_cell_center(k, k);
            assert_eq!(half_cell_of(c), (k, k));
        }
        // полутайлы 0 и 1 лежат в тайле 0, 2 и 3 — в тайле 1
        assert_eq!(tile_of_half(0, 1), (0, 0));
        assert_eq!(tile_of_half(2, 3), (1, 1));
        assert_eq!(tile_of_half(-1, -2), (-1, -1));
    }

    #[test]
    fn place_rejects_out_of_map_and_blocked_terrain() {
        let mut map = Map::open(8, 8);
        // rect(2,2): ячейки (0,0),(1,0),(0,1),(1,1) относительно якоря −(1,1)
        let f = Footprint::rect(2, 2);
        assert_eq!(check_place(&map, &f, (1, 1), 0), Ok(()));
        // якорь у края карты (полутайлов всего 16): маска вылезает
        assert_eq!(check_place(&map, &f, (16, 8), 0), Err(PlaceError::OutOfMap));
        assert_eq!(check_place(&map, &f, (0, 1), 0), Err(PlaceError::OutOfMap));
        // непроходимый тайл (1,1) = полутайлы 2..3
        map.set_blocked(1, 1, true);
        assert_eq!(check_place(&map, &f, (3, 3), 0), Err(PlaceError::Blocked));
        // занятость соседним зданием — теперь она в самой карте
        map.add_occupancy(9, 9, 1);
        assert_eq!(check_place(&map, &f, (9, 9), 0), Err(PlaceError::Blocked));
        map.add_occupancy(9, 9, -1);
        assert_eq!(check_place(&map, &f, (9, 9), 0), Ok(()));
        // запас в 2 полутайла ловит препятствие через тайл: якорь (5,5) даёт
        // ячейки 4..5, запас тянется до 2..7 и накрывает тайл (1,1)
        assert_eq!(check_place(&map, &f, (5, 5), 2), Err(PlaceError::Blocked));
        assert_eq!(check_place(&map, &f, (7, 7), 2), Ok(()));
    }

    /// `cHeightDelta = 0.275` (misc.script:4645, 4982-4996): на склоне не
    /// строят. Ровная карта проверку не замечает вовсе.
    #[test]
    fn place_rejects_steep_ground() {
        let f = Footprint::rect(2, 2);
        let mut map = Map::open(8, 8);
        // Ячейки якоря (5,5) — полуклетки 4..5 по обеим осям, все внутри
        // тайла (2,2); поднимаем одну вершину этого тайла на 1. Билинейно
        // это даёт под футпринтом перепад 0.5625 − 0.0625 = 0.5 > 0.275.
        map.set_height(3, 3, Fx::ONE);
        assert_eq!(check_place(&map, &f, (5, 5), 0), Err(PlaceError::TooSteep));

        let mut map = Map::open(8, 8);
        map.set_height(3, 3, height_delta() / 4);
        assert_eq!(check_place(&map, &f, (5, 5), 0), Ok(()));
    }

    /// Футпринт из `n` ячеек вдоль оси X через одну: ячейки ложатся в тайлы
    /// 1, 3, 5, … — их наборы вершин не пересекаются, поэтому высоту КАЖДОГО
    /// образца можно задать точно и порядок обхода известен (row-major,
    /// misc.script:4948-4949).
    fn strip(n: usize) -> Footprint {
        Footprint {
            w: 1,
            h: 1,
            cells: (0..n).map(|k| ((k as i32 * 4) as i16, 0)).collect(),
        }
    }

    /// Ровная площадка своей высоты под каждой ячейкой [`strip`]. Ширина
    /// карты ровно под `heights`: ячейка номер `heights.len()` уже вне карты.
    fn strip_map(heights: &[Fx]) -> Map {
        let mut map = Map::open(2 * heights.len() as u32, 8);
        for (k, h) in heights.iter().enumerate() {
            let t = 1 + 2 * k as i32;
            for vy in 1..=2 {
                for vx in t..=t + 1 {
                    map.set_height(vx, vy, *h);
                }
            }
        }
        map
    }

    /// НАМЕРЕННО СКОПИРОВАННАЯ СТРАННОСТЬ (misc.script:4986-4990, ADR-0011):
    /// накопление идёт через `else`, поэтому новый минимум максимум не
    /// обновляет, а часовой `maxheight = -10000` (misc.script:4653) может так
    /// и остаться нетронутым.
    #[test]
    fn steep_check_copies_the_else_of_the_original() {
        let fx = |n: i64, d: i64| Fx::from_num(n) / d;

        // Монотонно убывающие высоты: maxheight остаётся -10000 и проверка не
        // срабатывает НИКОГДА. Наивное max−min по всем образцам дало бы 0.6.
        let map = strip_map(&[fx(1, 1), fx(8, 10), fx(6, 10), fx(4, 10)]);
        assert_eq!(check_place(&map, &strip(4), (2, 2), 0), Ok(()));

        // 1.0 → 0.0 → 0.1: у оригинала дельта 0.1 (разрешено), у наивного
        // варианта 1.0 → отказ.
        let map = strip_map(&[fx(1, 1), Fx::ZERO, fx(1, 10)]);
        assert_eq!(check_place(&map, &strip(3), (2, 2), 0), Ok(()));

        // Рост сразу после минимума проверку берёт: 0.5 − 0.0 > 0.275.
        let map = strip_map(&[Fx::ZERO, fx(5, 10), Fx::ZERO]);
        assert_eq!(
            check_place(&map, &strip(3), (2, 2), 0),
            Err(PlaceError::TooSteep)
        );
        // Ровно на пороге — ещё можно (сравнение строгое).
        let map = strip_map(&[Fx::ZERO, height_delta(), Fx::ZERO]);
        assert_eq!(check_place(&map, &strip(3), (2, 2), 0), Ok(()));

        // Проверка стои́т ВНУТРИ цикла: ранний выход отдаёт TooSteep, хотя
        // четвёртая ячейка вылезает за карту. Карта на 3 ячейки, футпринт на 4.
        let map = strip_map(&[Fx::ZERO, fx(5, 10), Fx::ZERO]);
        assert_eq!(
            check_place(&map, &strip(4), (2, 2), 0),
            Err(PlaceError::TooSteep)
        );
    }

    /// `bwall` (misc.script:4974-4980, `docs/spec/walls.md` §6.1): занятая
    /// клетка стену не отклоняет и высоту с неё не отдаёт. Флаг включается
    /// вместе с блоком стен — см. док [`check_place_bwall`].
    #[test]
    fn wall_branch_skips_blocked_cell_and_its_height() {
        use crate::map::TAG_TERRAIN;
        let fx = |n: i64, d: i64| Fx::from_num(n) / d;
        // Средняя ячейка занята и стоит на скале высотой 5.
        let mut map = strip_map(&[Fx::ZERO, Fx::from_num(5), fx(1, 10)]);
        map.set_tag(6, 2, Layer::Buildings, TAG_TERRAIN);

        assert_eq!(
            check_place_bwall(&map, &strip(3), (2, 2), 0, false),
            Err(PlaceError::Blocked),
            "обычному зданию занятая клетка — отказ"
        );
        assert_eq!(
            check_place_bwall(&map, &strip(3), (2, 2), 0, true),
            Ok(()),
            "стене клетка пропускается, и её высота 5 в перепад не входит"
        );
    }
}
