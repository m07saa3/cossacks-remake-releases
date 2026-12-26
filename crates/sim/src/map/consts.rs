//! Числа карты из скриптов оригинала: девять тегов коллизии, константы высот
//! и сглаживания берега, пороги уклона, а также адресация полуклеток.

use super::*;

/// Полуклеток в тайле по каждой оси (`gc_collision_size = 0.5`,
/// dmscript.global:178).
pub const HALF_PER_TILE: i32 = 2;

// ---- Девять тегов коллизии (dmscript.global:84-92) ----------------------

/// Свободно.
pub const TAG_NONE: u8 = 0;
/// Мост.
pub const TAG_BRIDGE: u8 = 10;
/// Здание.
pub const TAG_BUILDING: u8 = 80;
/// «Приоритет суши» у групп
/// (`SetGroupCollisionPriorityByHandle(grHnd, gc_collisiontag_stretchland)`,
/// squad.script:734).
pub const TAG_STRETCHLAND: u8 = 85;
/// Вода.
pub const TAG_WATER: u8 = 87;
/// Стена.
pub const TAG_WALL: u8 = 95;
/// Непроходимый рельеф (крутой склон, заливка карманов).
pub const TAG_TERRAIN: u8 = 101;
/// Суша у берега (полоса `gc_WaterBorderSize`).
pub const TAG_LANDBORDER: u8 = 109;
/// Вода у берега.
pub const TAG_WATERBORDER: u8 = 110;

// ---- Константы высот ----------------------------------------------------

/// `cPlateauHeight = 2.964` (generatemap.inc:4).
pub fn plateau_height() -> Fx {
    Fx::from_num(2964) / 1000
}

/// `cHillHeight = cPlateauHeight/2.25` (generatemap.inc:5).
pub fn hill_height() -> Fx {
    Fx::from_num(2964) / 2250
}

/// `cRavineHeight = -cPlateauHeight` (generatemap.inc:6).
pub fn ravine_height() -> Fx {
    -plateau_height()
}

/// `cWaterHeight = -0.25` в разборе коллизии (texturemap.inc:30): ниже этой
/// отметки клетка с водой в маске становится тегом [`TAG_WATER`].
///
/// Покраска — [`Map::apply_mask_collision`]: условие оригинала
/// `gMapMask[ix,iy].b > 0 and height < cWaterHeight`, четыре вызова
/// `MapDrawCollision(.., gc_collisiontag_water, 1, True)`
/// (texturemap.inc:68-86).
pub fn water_height() -> Fx {
    -(Fx::ONE / 4)
}

/// `cWaterHeight = -1.1` в ПОСТРОЕНИИ высот (generatemap.inc:7) — множитель
/// синего канала маски. Не путать с одноимённой константой коллизии
/// [`water_height`] = −0.25 (texturemap.inc:30): у оригинала два разных
/// `cWaterHeight` в двух файлах.
pub fn mask_water_height() -> Fx {
    -(Fx::from_num(11) / 10)
}

/// Сторона водного поля в тайлах — `cWaterFieldSize = 2`
/// (generatemap.inc:649).
pub const WATER_FIELD_SIZE: i32 = 2;

/// `cOffsetY = -0.5` (generatemap.inc:688) — уровень глади водного поля.
/// Ядру она не нужна (коллизия считается по высотам вершин), но это ЧИСЛО
/// карты, а не рендера: клиент обязан взять его отсюда, а не выдумать.
pub fn water_field_y_offset() -> Fx {
    -(Fx::ONE / 2)
}

// ---- Сглаживание высот у воды (generatemap.inc:218-245, 612-640) ---------

/// `power = 0.35` у прибрежного `_misc_SmoothTerrainCustom`
/// (generatemap.inc:637).
pub(super) fn shore_smooth_power() -> Fx {
    Fx::from_num(35) / 100
}

/// `lerp = 0.5` там же.
pub(super) fn shore_smooth_lerp() -> Fx {
    Fx::ONE / 2
}

/// `maxh = -0.01` там же: сглаживаются только вершины ниже этой отметки
/// (`minh = -100` в наших высотах недостижим и потому опущен — самая низкая
/// возможная высота маски равна `cWaterHeight = -1.1`).
pub(super) fn shore_smooth_max_h() -> Fx {
    -(Fx::ONE / 100)
}

/// Проходов прибрежного сглаживания — 3 (`for i:=0 to 2`,
/// generatemap.inc:612).
pub(super) const SHORE_SMOOTH_PASSES: u32 = 3;

/// Радиус поиска воды вокруг вершины при сглаживании, тайлы
/// (`const rad = 2`, generatemap.inc:625).
pub(super) const SHORE_SMOOTH_RADIUS: i32 = 2;

/// `cWaterShoreHeight = -0.1` (texturemap.inc:31).
pub fn water_shore_height() -> Fx {
    -(Fx::ONE / 10)
}

/// `cDiff1 = 0.5` (texturemap.inc:63): перепад высот между соседними по оси
/// вершинами больше этого — непроходимо.
pub(super) fn slope_axis() -> Fx {
    Fx::ONE / 2
}

/// `cDiff2 = 0.55` (texturemap.inc:64): то же по диагонали.
pub(super) fn slope_diag() -> Fx {
    Fx::from_num(55) / 100
}

/// `gc_WaterBorderSize = 3` (dmscript.global:819) — радиус полосы берега в
/// полуклетках (misc.script:5194).
pub(super) const WATER_BORDER_SIZE: i32 = 3;

/// Слой решётки коллизий — аргумент `bBuildings` у `GetMapCollisionTag`
/// (dmscript.global:84-92).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// `bBuildings = false`: по этому слою ходят юниты.
    Units,
    /// `bBuildings = true`: по этому слою проверяется место под постройку.
    Buildings,
}

/// Способ передвижения: чем определяется набор проходимых тегов
/// (squad.script:727-736).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locomotion {
    /// Приоритет 85 + `ctpoGreater`.
    Land,
    /// Приоритет 87 + `ctpoEqual`.
    Ship,
}

/// Проходим ли тег для способа передвижения. Допущение 1 модуля.
pub fn tag_passable(tag: u8, loco: Locomotion) -> bool {
    match loco {
        // Гипотеза «<= 85» минус здание: см. допущение 1.
        Locomotion::Land => matches!(tag, TAG_NONE | TAG_BRIDGE | TAG_STRETCHLAND),
        Locomotion::Ship => tag == TAG_WATER,
    }
}

/// Полуклетка, в которой лежит координата: `floor(2*x)` (misc.script:5165).
pub fn half_of(v: Fx) -> i32 {
    (v * HALF_PER_TILE as i64).floor().to_num::<i32>()
}

/// Полуклетка точки.
pub fn half_cell_of(p: V2) -> (i32, i32) {
    (half_of(p.x), half_of(p.y))
}

/// Центр полуклетки: `k/2 + 0.25`.
pub fn half_cell_center(hx: i32, hz: i32) -> V2 {
    let q = Fx::ONE / 4;
    let half = Fx::ONE / 2;
    V2::new(Fx::from_num(hx) * half + q, Fx::from_num(hz) * half + q)
}

/// Тайл, которому принадлежит полуклетка.
pub fn tile_of_half(hx: i32, hz: i32) -> (i32, i32) {
    (hx.div_euclid(HALF_PER_TILE), hz.div_euclid(HALF_PER_TILE))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// §5.1 спеки: адресация полуклеток. Оригинальная формула
    /// `i = floor(2*x + W)` в системе с началом в центре карты; наша система
    /// сдвинута на `+W/2`, поэтому проверяем ту же пару точек в наших
    /// координатах: `x = -160` оригинала = `0` у нас, `x = 159.5` = `319.5`.
    #[test]
    fn half_cell_addressing_matches_original() {
        let w = 320;
        assert_eq!(half_of(Fx::ZERO), 0);
        assert_eq!(half_of(Fx::from_num(3195) / 10), 2 * w - 1);
        // Полуклетка покрывает [k/2, (k+1)/2): границы включительно слева.
        assert_eq!(half_of(Fx::ONE / 2), 1);
        assert_eq!(half_of(Fx::ONE / 2 - Fx::DELTA), 0);
        // Обратно: центр полуклетки k — это k/2 + 0.25.
        for k in [0, 1, 2, 639] {
            assert_eq!(half_of(half_cell_center(k, 0).x), k);
        }
        // Отрицательные координаты (за краем карты) уходят в минус, а не в 0.
        assert_eq!(half_of(-Fx::ONE / 4), -1);
    }

    #[test]
    fn half_cell_geometry() {
        let m = Map::open(4, 3);
        assert_eq!((m.half_width(), m.half_height()), (8, 6));
        assert_eq!(m.half_cells(), 48);
        assert_eq!(m.half_idx(-1, 0), None);
        assert_eq!(m.half_idx(8, 0), None);
        assert_eq!(m.half_idx(7, 5), Some(47));
        assert_eq!(tile_of_half(7, 5), (3, 2));
        assert_eq!(tile_of_half(-1, -1), (-1, -1));
    }

    /// Проходимость по тегам: гипотеза §6.1 спеки с исключением для здания.
    #[test]
    fn tag_passability_hypothesis() {
        for t in [TAG_NONE, TAG_BRIDGE, TAG_STRETCHLAND] {
            assert!(
                tag_passable(t, Locomotion::Land),
                "тег {t} обязан пускать пехоту"
            );
        }
        for t in [
            TAG_BUILDING,
            TAG_WATER,
            TAG_WALL,
            TAG_TERRAIN,
            TAG_LANDBORDER,
            TAG_WATERBORDER,
        ] {
            assert!(!tag_passable(t, Locomotion::Land), "тег {t} пехоте закрыт");
        }
        // Корабль ходит ровно по воде: ctpoEqual(87).
        assert!(tag_passable(TAG_WATER, Locomotion::Ship));
        for t in [TAG_NONE, TAG_BRIDGE, TAG_WATERBORDER, TAG_LANDBORDER] {
            assert!(!tag_passable(t, Locomotion::Ship));
        }
    }

    #[test]
    fn height_constants_match_scripts() {
        // 2.964 (generatemap.inc:4) и 2.964/2.25 (generatemap.inc:5). Точных
        // дробей в Q32.32 у них нет, поэтому допуск — тысячная.
        let tol = Fx::ONE / 1000;
        assert!((plateau_height() * 1000 - Fx::from_num(2964)).abs() < tol);
        assert!((hill_height() * 2250 - Fx::from_num(2964)).abs() < tol);
        assert_eq!(ravine_height(), -plateau_height());
        assert_eq!(water_height() * 4, -Fx::ONE);
        assert!((water_shore_height() * 10 + Fx::ONE).abs() < tol);
        assert_eq!(slope_axis() * 2, Fx::ONE);
        assert!((slope_diag() * 100 - Fx::from_num(55)).abs() < tol);
    }
}
