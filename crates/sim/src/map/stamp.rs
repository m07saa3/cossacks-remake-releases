//! Постановка ШТАМПА паттерна на карту: поле высот, сглаживание шва и
//! печёная коллизия (`docs/spec/terrain-relief.md` §3.3-3.7).
//!
//! # Откуда правило
//!
//! Скрипты игры сюда не достают: `StandPatternWithAngle` — движковая функция,
//! и спека оставляла способ совмещения полей высот открытым вопросом (§6.1,
//! три варианта на выбор). Ответ снят с кода оригинала — `cossacks.exe`,
//! `FUN_00755f30` @0x00755f30 (тело `StandPatternWithAngle`), ключи записи
//! читает `FUN_0075c388` @0x0075c388, ядро сглаживания шва — `FUN_00755db4`
//! @0x00755db4. Разбор:
//!
//! ```text
//! vMinX = standX - (W-1) div 2;  vMinZ = standZ - (H-1) div 2
//! H0 = RayCastHeight(standX, standZ)          # высота земли ПОД ТОЧКОЙ
//!                                             # постановки, вызов @0x00756435
//! для каждой вершины (c, r), c < W-1, r < H-1, маска[r][c] == 0:
//!    raw = поле_высот[r][c]
//!    hf  = ReplaceForWater ? raw*Scale : (raw - Min)*Scale + Min
//!    cur = высота(vMinX+c, vMinZ+r)
//!    h   = ReplaceForWater ? hf + Offset
//!        : Replace         ? H0 + hf + Offset
//!        :                   cur + (H0 - cur)*TerrainScale + hf + Offset
//! ```
//!
//! Три следствия, каждое наблюдаемо:
//!
//! 1. **Высоты кладутся только на клетки МАСКИ** — там же, где штамп занимает
//!    место. Штамп с нулевым полем (шахта, `g_mnt_1…6`) ничего не поднимает,
//!    но ВЫРАВНИВАЕТ свою площадку по `H0`. Вариант «(б) максимум по модулю»
//!    из §6.1 давал бы то же самое только на ровной земле.
//! 2. **`TerrainScale = 1` во всех 680 записях библиотеки**, а при единице
//!    `cur` сокращается: `h = H0 + hf + Offset`. То есть штамп кладёт свой
//!    профиль АБСОЛЮТНО, привязываясь к земле одной точкой — своим центром.
//! 3. **Последний ряд и последний столбец вершин не трогаются**: движок
//!    копирует тайловую маску `(W-1)×(H-1)` в массив вершин `W×H` и заполняет
//!    хвост единицами (@0x00755f30, циклы до `local_48[...] = 1`). Та же
//!    ошибка на единицу, что у проверки места (`match-map.md` §3.3).
//!
//! Коллизия штампа (`CollisionStand`) кладётся **только на свободные
//! полуклетки**: движок читает текущий тег и пишет, лишь если тот ноль. Вода
//! и обрыв, посчитанные до штампа, переживают постановку.

use data::patterns::{Stamp, STAMP_COLLISION_PER_TILE};

use super::*;

/// Центр по X/Z записывается после переноса с 24 значащими битами
/// (cossacks.exe:0x75c0d7–0x75c0fc, fstp dword). Сохраняем это округление
/// в Q32.32: иначе погрешность локальной позиции оставляет щель на стыке.
fn water_center(value: Fx) -> Fx {
    let bits = value.to_bits();
    let significant = i64::BITS - bits.unsigned_abs().leading_zeros();
    if significant <= 24 {
        return value;
    }
    let step = 1_i64 << (significant - 24);
    let lower = bits & -step;
    let tail = bits - lower;
    // На точной середине берём чётное кратное шага.
    if tail > step / 2 || (tail == step / 2 && lower & step != 0) {
        Fx::from_bits(lower.saturating_add(step))
    } else {
        Fx::from_bits(lower)
    }
}

impl Map {
    /// Поставить штамп центром в вершину `(sx, sz)`: высоты, шов, коллизия.
    ///
    /// Якорь постановки — `_misc_CheckStandPattern` (misc.script:3404-3426):
    /// `vMin = floor(stand + offset - (m-1) div 2)`; `OffsetX`/`OffsetZ` у
    /// рельефных записей нулевые, поворота в генераторе нет (§3.4).
    pub fn stand_pattern(&mut self, s: &Stamp, sx: i32, sz: i32) {
        let h0 = self.height_at_vertex(sx, sz);
        self.stand_pattern_heights(s, sx, sz, h0);
        self.stand_pattern_collision(s, sx, sz);
        if !s.waters.is_empty() {
            self.stand_pattern_waters(s, sx, sz, h0);
        }
    }

    /// N-K136. Для desert_lake_1…12 угол, смещения и ObjectsOffset нулевые,
    /// ObjectsScale = 1 (generator.cfg:2314–2361, pattern.lib:1066348–1066376).
    /// Опора — середина габарита вершин, включая дробную часть (0x75609e–61ab).
    /// Уровень H0 снят до деформации. Имя поля не участвует в адресации
    /// (0x75c013–c155): переносим именно Position, без привязки к сетке моря.
    fn stand_pattern_waters(&mut self, s: &Stamp, sx: i32, sz: i32, h0: Fx) {
        let (ox, oz) = Self::stamp_origin(s, sx, sz);
        let cx = Fx::from_num(ox) + Fx::from_num(s.tiles_x()) / 2;
        let cz = Fx::from_num(oz) + Fx::from_num(s.tiles_z()) / 2;
        let base = if s.height_field.as_ref().is_some_and(|h| h.replace_for_water) {
            Fx::ZERO
        } else {
            h0
        };
        let half = Fx::from_num(WATER_FIELD_SIZE) / 2;
        for w in &s.waters {
            let x = water_center(cx + Fx::from_bits(w.x_bits));
            let z = water_center(cz + Fx::from_bits(w.z_bits));
            if x + half > 0
                && x - half < self.width as i32
                && z + half > 0
                && z - half < self.height as i32
            {
                self.stamp_waters.push(StampWaterField {
                    x,
                    y: base + Fx::from_bits(w.y_bits),
                    z,
                });
            }
        }
        self.stamp_waters.sort_by_key(|w| w.z);
    }

    /// Левый верхний угол штампа, поставленного центром в `(sx, sz)`.
    fn stamp_origin(s: &Stamp, sx: i32, sz: i32) -> (i32, i32) {
        (
            sx - (s.width as i32 - 1) / 2,
            sz - (s.height as i32 - 1) / 2,
        )
    }

    /// Поле высот штампа (см. разбор в шапке модуля).
    fn stand_pattern_heights(&mut self, s: &Stamp, sx: i32, sz: i32, h0: Fx) {
        let Some(hf) = s.height_field.as_ref() else {
            return;
        };
        if !hf.stand || hf.heights.is_empty() {
            return;
        }
        let (min_x, min_z) = Self::stamp_origin(s, sx, sz);
        // Масштабы приходят битами `Fx`, а не тысячными: `HeightFieldScale`
        // у `hil1` записан как `0.649999976158142` (`pattern.lib:33094`).
        let scale = Fx::from_bits(hf.scale_bits);
        let terrain_scale = Fx::from_bits(hf.terrain_scale_bits);
        let field_min = Fx::from_bits(hf.min_bits);
        let offset = Fx::from_bits(hf.offset_bits);
        for r in 0..s.tiles_z() {
            for c in 0..s.tiles_x() {
                if !s.mask_cell(c, r) {
                    continue;
                }
                let raw = Fx::from_bits(hf.heights[(r * s.width + c) as usize]);
                // Масштаб отсчитывается от `HeightFieldMin` — кэша минимума
                // сырого поля, а не от нуля (@0x00755f30).
                let scaled = if hf.replace_for_water {
                    raw * scale
                } else {
                    (raw - field_min) * scale + field_min
                };
                let (vx, vz) = (min_x + c as i32, min_z + r as i32);
                let h = if hf.replace_for_water {
                    scaled + offset
                } else if hf.replace {
                    h0 + scaled + offset
                } else {
                    let cur = self.height_at_vertex(vx, vz);
                    cur + (h0 - cur) * terrain_scale + scaled + offset
                };
                self.set_height(vx, vz, h);
            }
        }
        self.smooth_pattern_seam(s, min_x, min_z);
    }

    /// Сглаживание ШВА штампа (`HeightFieldSmooth`, @0x00755f30 + ядро
    /// @0x00755db4). Гоняется по вершинам штампа, у которых сосед лежит уже
    /// вне маски (или которые сами на краю штампа), диском радиуса
    /// `SmoothRadius − SmoothOffset` вокруг такой вершины, `SmoothFactor` раз:
    ///
    /// ```text
    /// если (x-cx)² + (z-cz)² < R²:  h(x,z) = (h(x±1,z) + h(x,z±1)) / 4
    /// ```
    ///
    /// Соседи здесь ОСЕВЫЕ — в отличие от `_misc_SmoothTerrainCustom`
    /// (generatemap.inc:230-240), который усредняет по диагональным. Правка
    /// идёт на месте, поэтому порядок обхода диска — часть ответа.
    fn smooth_pattern_seam(&mut self, s: &Stamp, min_x: i32, min_z: i32) {
        let Some(hf) = s.height_field.as_ref() else {
            return;
        };
        if !hf.smooth {
            return;
        }
        let radius = hf.smooth_radius - hf.smooth_offset;
        if radius <= 0 || hf.smooth_factor <= 0 {
            return;
        }
        let (tx, tz) = (s.tiles_x() as i32, s.tiles_z() as i32);
        for r in 0..tz {
            for c in 0..tx {
                if !s.mask_cell(c as u32, r as u32) || !seam(s, c, r) {
                    continue;
                }
                for _ in 0..hf.smooth_factor {
                    self.smooth_disc(min_x + c, min_z + r, radius);
                }
            }
        }
    }

    /// Диск сглаживания вокруг вершины `(cx, cz)`: `h = (l+r+t+b)/4`.
    fn smooth_disc(&mut self, cx: i32, cz: i32, radius: i32) {
        let r2 = radius * radius;
        for x in cx - radius..=cx + radius {
            for z in cz - radius..=cz + radius {
                let (dx, dz) = (x - cx, z - cz);
                if dx * dx + dz * dz >= r2 {
                    continue;
                }
                let sum = self.height_at_vertex(x - 1, z)
                    + self.height_at_vertex(x + 1, z)
                    + self.height_at_vertex(x, z - 1)
                    + self.height_at_vertex(x, z + 1);
                self.set_height(x, z, sum / 4);
            }
        }
    }

    /// Печёная коллизия штампа: [`STAMP_COLLISION_PER_TILE`] полуклеток на
    /// тайл в порядке `colind` (`savemapterraindata.inc:19`). Пишется ТОЛЬКО
    /// поверх нулевого тега — так делает движок (@0x00755f30, проверка
    /// текущего тега перед записью), поэтому вода и берег штамп переживают.
    ///
    /// **Допущение**: движок читает и пишет один слой, а у нас их два. Пишем
    /// в ОБА, как `MapDrawCollision(..., bLayer = True)` пишет рельеф из
    /// уклона (texturemap.inc:83-128): по обрыву штампа нельзя ни ходить, ни
    /// строить. Читаем слой юнитов.
    fn stand_pattern_collision(&mut self, s: &Stamp, sx: i32, sz: i32) {
        if !s.collision_stand || s.collision.is_empty() {
            return;
        }
        let (min_x, min_z) = Self::stamp_origin(s, sx, sz);
        for r in 0..s.tiles_z() {
            for c in 0..s.tiles_x() {
                if !s.mask_cell(c, r) {
                    continue;
                }
                let base = (r * s.tiles_x() + c) as usize * STAMP_COLLISION_PER_TILE;
                for k in 0..STAMP_COLLISION_PER_TILE {
                    let tag = s.collision[base + k];
                    if tag == TAG_NONE {
                        continue;
                    }
                    let hx = (min_x + c as i32) * HALF_PER_TILE + (k as i32) / 2;
                    let hz = (min_z + r as i32) * HALF_PER_TILE + (k as i32) % 2;
                    if self.half_idx(hx, hz).is_none() {
                        continue;
                    }
                    if self.tag(hx, hz, Layer::Units) == TAG_NONE {
                        self.set_tag_both(hx, hz, tag);
                    }
                }
            }
        }
    }
}

/// Вершина штампа на ШВЕ: сама на краю штампа либо хоть один из восьми
/// соседей вне маски. Массив вершин у движка на ряд шире тайловой маски, а
/// последний ряд и столбец заполнены единицами, поэтому «вне маски» — это и
/// «за последним рядом» (@0x00755f30).
fn seam(s: &Stamp, c: i32, r: i32) -> bool {
    let (tx, tz) = (s.tiles_x() as i32, s.tiles_z() as i32);
    if c == 0 || r == 0 || c + 1 >= tx || r + 1 >= tz {
        return true;
    }
    for dz in -1..=1 {
        for dx in -1..=1 {
            if (dx, dz) != (0, 0) && !s.mask_cell((c + dx) as u32, (r + dz) as u32) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use data::patterns::{HeightField, HEIGHT_ONE_BITS};

    /// Плоский штамп `w×h` вершин: маска пустая (участвуют все клетки),
    /// поле высот задаётся построчно в тайлах ×1000.
    fn stamp(w: u32, h: u32, milli_heights: &[i64]) -> Stamp {
        Stamp {
            name: "t".into(),
            width: w,
            height: h,
            mask: vec![0; ((w - 1) * (h - 1)) as usize],
            objects: vec![],
            waters: vec![],
            height_field: Some(HeightField {
                stand: true,
                scale_bits: HEIGHT_ONE_BITS,
                terrain_scale_bits: HEIGHT_ONE_BITS,
                smooth_radius: 2,
                smooth_factor: 4,
                heights: milli_heights
                    .iter()
                    .map(|m| (Fx::from_num(*m) / 1000).to_bits())
                    .collect(),
                ..HeightField::default()
            }),
            collision_stand: true,
            collision: vec![0; ((w - 1) * (h - 1)) as usize * STAMP_COLLISION_PER_TILE],
        }
    }

    fn fx(milli: i64) -> Fx {
        Fx::from_num(milli) / 1000
    }

    #[test]
    fn water_center_keeps_fractions_and_rounds_ties_to_even() {
        assert_eq!(water_center(Fx::ZERO), Fx::ZERO);
        assert_eq!(water_center(Fx::DELTA), Fx::DELTA);
        // Для [128, 256) шаг равен 2⁻¹⁶ тайла.
        let x = fx(172500);
        let half = Fx::from_bits(1 << 15);
        for sign in [1, -1] {
            assert_eq!(water_center((x + half) * sign), x * sign);
            assert_eq!(water_center((x + half * 3) * sign), (x + half * 4) * sign);
            assert_eq!(
                water_center((x + half + Fx::DELTA) * sign),
                (x + half * 2) * sign
            );
        }
    }

    #[test]
    fn oasis_water_covers_shared_edge_below_surface() {
        // desert_lake_2, pattern.lib:1071181–83,1071191–93. Первый X
        // записан на 2⁻²¹ тайла правее −1,5. На стыке дно ниже воды.
        let mut s = stamp(4, 3, &[0; 12]);
        let level = Fx::from_bits(-3_582_002_688);
        s.waters = [fx(-1500).to_bits() + (1 << 11), fx(-3500).to_bits()]
            .map(|x_bits| data::patterns::StampWater {
                x_bits,
                y_bits: level.to_bits(),
                z_bits: fx(5000).to_bits(),
            })
            .into();
        let mut map = Map::open(320, 320);
        let edge = V2::from_int(172, 180);
        map.set_height(172, 180, fx(-924));
        map.stand_pattern(&s, 174, 175);
        assert_eq!(map.water_surface_at(edge), Some(level));
        assert_eq!(map.surface_height_at(edge), level);
    }

    #[test]
    fn oasis_uses_vertex_midpoint_and_height_before_depression() {
        let mut map = Map::open(12, 12);
        map.set_height(5, 4, fx(250));
        let mut s = stamp(5, 4, &[-1600; 20]);
        s.waters.push(data::patterns::StampWater {
            x_bits: fx(1000).to_bits(),
            y_bits: fx(-750).to_bits(),
            z_bits: fx(-500).to_bits(),
        });
        map.stand_pattern(&s, 5, 4);
        // Z штампа начинается на 3 и заканчивается на 6. У поля с
        // центром (6,4) границы (5,3)..(7,5) вне чётной решётки моря.
        assert_eq!(
            map.stamp_water_fields(),
            &[StampWaterField {
                x: fx(6000),
                y: fx(-500),
                z: fx(4000),
            }]
        );
        let center = V2::from_int(6, 4);
        assert_eq!(map.height_at(center), fx(250) + fx(-1600));
        assert_eq!(map.surface_height_at(center), fx(-500));
        assert!(map.is_water_at(V2::from_int(5, 3)));
        assert!(!map.is_water_at(V2::from_int(7, 4)));
        assert!(!map.is_water_at(V2::from_int(6, 5)));
        assert!(!map.is_water_field(3, 2));
        assert_eq!(map.water_field_count(), 1);

        // Добавление поля с меньшим Z не ломает поиск по обоим рядам.
        s.height_field.as_mut().unwrap().replace_for_water = true;
        map.set_height(2, 2, fx(500));
        map.stand_pattern(&s, 2, 2);
        assert_eq!(map.water_surface_at(V2::from_int(3, 2)), Some(fx(-750)));
        assert_eq!(map.water_surface_at(center), Some(fx(-500)));
    }

    #[test]
    fn oasis_survives_replay_snapshot_and_changes_hash() {
        use crate::{scenario, snapshot, Replay};
        let mut replay = scenario::gathering(1, 2, 42);
        let mut s = stamp(3, 3, &[0; 9]);
        let before = snapshot::state_hash(&replay.world());
        s.waters.push(data::patterns::StampWater {
            x_bits: 0,
            y_bits: fx(-800).to_bits(),
            z_bits: 0,
        });
        replay.map.stand_pattern(&s, 3, 3);
        let decoded = Replay::decode(&replay.encode().unwrap()).unwrap();
        assert_eq!(decoded.map, replay.map);
        let world = decoded.world();
        let restored = snapshot::load(&snapshot::save(&world).unwrap()).unwrap();
        assert_eq!(
            restored.map.water_surface_at(V2::from_int(3, 3)),
            Some(fx(-800))
        );
        assert_ne!(before, snapshot::state_hash(&world));
        assert_eq!(
            snapshot::state_hash(&world),
            snapshot::state_hash(&restored)
        );
    }

    /// Штамп кладёт своё поле высот в клетки маски и НЕ трогает последний ряд
    /// и столбец вершин (ошибка на единицу оригинала).
    #[test]
    fn stamp_writes_its_field_but_not_the_last_row_and_column() {
        let mut m = Map::open(8, 8);
        // 3×3 вершины = 2×2 тайла; поле поднимает всё на 1 тайл.
        let s = stamp(
            3,
            3,
            &[1000, 1000, 1000, 1000, 1000, 1000, 1000, 1000, 1000],
        );
        m.stand_pattern(&s, 4, 4);
        // Центр 3×3 вершин при (4,4) — угол (3,3).
        for (vx, vz) in [(3, 3), (4, 3), (3, 4), (4, 4)] {
            assert_eq!(m.height_at_vertex(vx, vz), fx(1000), "вершина {vx},{vz}");
        }
        // Последний ряд/столбец вершин штампа (5) остались нулевыми.
        for (vx, vz) in [(5, 3), (5, 5), (3, 5)] {
            assert_eq!(m.height_at_vertex(vx, vz), Fx::ZERO, "вершина {vx},{vz}");
        }
    }

    /// Маска: клетка с ненулевым байтом не участвует ни в занятости, ни в
    /// высотах.
    #[test]
    fn masked_out_cells_keep_their_height() {
        let mut m = Map::open(8, 8);
        let mut s = stamp(3, 3, &[2000; 9]);
        // Клетки маски 2×2: гасим левую верхнюю.
        s.mask = vec![1, 0, 0, 0];
        m.stand_pattern(&s, 4, 4);
        assert_eq!(m.height_at_vertex(3, 3), Fx::ZERO, "гашёная клетка");
        assert_eq!(m.height_at_vertex(4, 3), fx(2000));
        assert_eq!(m.height_at_vertex(3, 4), fx(2000));
    }

    /// `TerrainScale = 1`: штамп кладёт профиль АБСОЛЮТНО, привязываясь к
    /// земле высотой в точке постановки, а не складываясь с ней.
    #[test]
    fn terrain_scale_one_binds_the_stamp_to_the_stand_point() {
        let mut m = Map::open(8, 8);
        // Земля: ступенька в 1 тайл на всей левой половине.
        for vz in 0..=8 {
            for vx in 0..=4 {
                m.set_height(vx, vz, fx(1000));
            }
        }
        let s = stamp(3, 3, &[500; 9]);
        // Точка постановки (4,4) стоит на ступеньке: H0 = 1.0.
        m.stand_pattern(&s, 4, 4);
        for (vx, vz) in [(3, 3), (4, 3), (3, 4), (4, 4)] {
            assert_eq!(
                m.height_at_vertex(vx, vz),
                fx(1500),
                "H0 + hf, а не cur + hf: вершина {vx},{vz}"
            );
        }
    }

    /// `HeightFieldScale` считается ОТ `HeightFieldMin`, а не от нуля:
    /// `hf = (raw − Min)·Scale + Min`.
    #[test]
    fn scale_is_measured_from_the_recorded_minimum() {
        let mut m = Map::open(8, 8);
        let mut s = stamp(3, 3, &[3000; 9]);
        let hf = s.height_field.as_mut().expect("поле высот");
        hf.scale_bits = fx(500).to_bits();
        hf.min_bits = fx(1000).to_bits();
        m.stand_pattern(&s, 4, 4);
        // (3.0 − 1.0)·0.5 + 1.0 = 2.0.
        assert_eq!(m.height_at_vertex(3, 3), fx(2000));
    }

    /// Печёная коллизия ложится ровно на четыре полуклетки тайла в порядке
    /// `colind` и НЕ затирает уже занятый тег.
    #[test]
    fn baked_collision_lands_on_free_half_cells_only() {
        let mut m = Map::open(8, 8);
        let mut s = stamp(3, 3, &[0; 9]);
        // Тайл (0,0) штампа: занята полуклетка colind = 2 → смещение (+0.5, 0).
        s.collision = vec![0; 16];
        s.collision[2] = TAG_TERRAIN;
        // Полуклетка colind = 1 у того же тайла уже вода — её не трогаем.
        m.set_tag_both(3 * HALF_PER_TILE, 3 * HALF_PER_TILE + 1, TAG_WATER);
        s.collision[1] = TAG_TERRAIN;
        m.stand_pattern(&s, 4, 4);
        assert_eq!(
            m.tag(3 * HALF_PER_TILE + 1, 3 * HALF_PER_TILE, Layer::Units),
            TAG_TERRAIN
        );
        assert_eq!(
            m.tag(3 * HALF_PER_TILE + 1, 3 * HALF_PER_TILE, Layer::Buildings),
            TAG_TERRAIN,
            "обрыв штампа непроходим и незастраиваем"
        );
        assert_eq!(
            m.tag(3 * HALF_PER_TILE, 3 * HALF_PER_TILE + 1, Layer::Units),
            TAG_WATER,
            "штамп не затирает воду"
        );
        assert_eq!(
            m.tag(3 * HALF_PER_TILE, 3 * HALF_PER_TILE, Layer::Units),
            TAG_NONE
        );
    }

    /// `HeightFieldStand = False` — штамп высоты не ставит вовсе.
    #[test]
    fn stand_false_leaves_the_terrain_alone() {
        let mut m = Map::open(8, 8);
        let mut s = stamp(3, 3, &[3000; 9]);
        s.height_field.as_mut().expect("поле высот").stand = false;
        m.stand_pattern(&s, 4, 4);
        assert_eq!(m.height_at_vertex(3, 3), Fx::ZERO);
    }

    /// Ядро сглаживания шва — по ОСЕВЫМ соседям (а не по диагональным, как у
    /// `_misc_SmoothTerrainCustom`): «крестовая» конфигурация меняется,
    /// «диагональная» — нет.
    #[test]
    fn seam_kernel_averages_axial_neighbours() {
        let mut m = Map::open(8, 8);
        m.set_height(3, 4, fx(1000));
        m.set_height(5, 4, fx(1000));
        m.set_height(4, 3, fx(3000));
        m.set_height(4, 5, fx(3000));
        m.smooth_disc(4, 4, 1);
        assert_eq!(m.height_at_vertex(4, 4), fx(2000));
    }
}
