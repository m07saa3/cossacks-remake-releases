//! Теги коллизии и занятость: чтение и запись тега полуклетки по слоям,
//! проходимость, блокировка тайла и счётчик построек на клетке.

use super::*;

impl Map {
    /// Тег полуклетки в слое. Вне карты — [`TAG_TERRAIN`] (край карты
    /// непроходим и застроить его нельзя).
    ///
    /// Стена побеждает здание: у сегмента `Priority = 95`, у здания — 80, а
    /// `MapDrawCollision` пишет по приоритету. Пересечения футпринтов
    /// валидация не допускает, поэтому развилка достижима только через
    /// [`crate::World::place_building_forced`] (стартовая расстановка).
    pub fn tag(&self, hx: i32, hz: i32, layer: Layer) -> u8 {
        match self.half_idx(hx, hz) {
            None => TAG_TERRAIN,
            Some(i) => {
                if self.wall_occupied(i) {
                    TAG_WALL
                } else if self.occupied[i] != 0 {
                    TAG_BUILDING
                } else {
                    self.layer(layer)[i]
                }
            }
        }
    }

    /// `GetMapCollisionTag(x, z, bBuildings)` (dmscript.global:84-92) — тег
    /// полуклетки, в которой лежит ТОЧКА. Обёртка над [`Map::tag`]: оригинал
    /// принимает мировые координаты, а не индексы.
    pub fn tag_at(&self, p: V2, layer: Layer) -> u8 {
        let (hx, hz) = half_cell_of(p);
        self.tag(hx, hz, layer)
    }

    /// `GetMapCollisionTagInRadius(x, z, rad, True)` — МАКСИМУМ тега по
    /// квадрату `(2*rad+1)²` полуклеток вокруг точки.
    ///
    /// «Максимум» — не догадка, а разбор корпуса. Обе функции скрипта живут в
    /// одном теле Ghidra: `GetMapCollisionTag` — вход `FUN_00689c24`,
    /// `GetMapCollisionTagInRadius` — вход `LAB_00689d58`, тот же адрес плюс
    /// `0x134` (регистрация обеих — `FUN_00686cbc`). Тело `InRadius`
    /// (дизассемблер `0x00689d58`) заводит `ebx = -rad`, `esi = -rad` и два
    /// счётчика по `2*rad+1`, а тег каждой клетки (`+0x1c`) и каждого слоя
    /// (`+0x14`, под флагом `buselayers`) сводит вызовом `FUN_0043a1f4`
    /// (`0x00689e32`), который целиком равен
    /// `if (a <= b) then a := b; return a`. Тег своей полуклетки у нас уже
    /// учитывает стену и здание ([`Map::tag`]), то есть `buselayers = True`.
    ///
    /// Единственный вызов в скриптах — среда взрыва
    /// (`doexplode.inc:30`, `doexplodecustom.inc:77`) с `rad = 1`.
    pub fn tag_in_radius(&self, p: V2, rad: i32, layer: Layer) -> u8 {
        let (hx, hz) = half_cell_of(p);
        let mut best = 0u8;
        for dz in -rad..=rad {
            for dx in -rad..=rad {
                best = best.max(self.tag(hx + dx, hz + dz, layer));
            }
        }
        best
    }

    /// Занята ли полуклетка стеной (счётчик может быть пустым у мира,
    /// поднятого из снапшота без этого поля).
    fn wall_occupied(&self, i: usize) -> bool {
        self.occupied_wall.get(i).is_some_and(|c| *c != 0)
    }

    fn layer(&self, layer: Layer) -> &[u8] {
        match layer {
            Layer::Units => &self.tags,
            Layer::Buildings => &self.tags_buildings,
        }
    }

    /// Записать тег рельефа в один слой (`MapDrawCollision(.., bLayer)`).
    pub fn set_tag(&mut self, hx: i32, hz: i32, layer: Layer, tag: u8) {
        if let Some(i) = self.half_idx(hx, hz) {
            match layer {
                Layer::Units => self.tags[i] = tag,
                Layer::Buildings => self.tags_buildings[i] = tag,
            }
        }
    }

    /// Записать тег рельефа в оба слоя (вызовы с `bLayer = True`).
    pub fn set_tag_both(&mut self, hx: i32, hz: i32, tag: u8) {
        self.set_tag(hx, hz, Layer::Units, tag);
        self.set_tag(hx, hz, Layer::Buildings, tag);
    }

    /// Проходима ли полуклетка для способа передвижения в слое.
    pub fn passable(&self, hx: i32, hz: i32, loco: Locomotion, layer: Layer) -> bool {
        tag_passable(self.tag(hx, hz, layer), loco)
    }

    /// Непроходима ли полуклетка для сухопутного юнита (слой юнитов) —
    /// основной запрос движения и поиска пути.
    pub fn blocked_half(&self, hx: i32, hz: i32) -> bool {
        self.blocked_half_loco(hx, hz, Locomotion::Land)
    }

    /// То же для ЗАДАННОГО способа передвижения: корабль ходит по тегу воды
    /// (`gc_collisiontag_water = 87`, `squad.script:727-730`), пехота — по
    /// сухопутным тегам. Локомоцию выбирает вызывающий по классу юнита
    /// ([`crate::UnitClass::locomotion`]); одноимённая сухопутная обёртка
    /// оставлена ради двух десятков вызовов, которым локомоция не нужна
    /// (постановка зданий, стены, ресурсы).
    pub fn blocked_half_loco(&self, hx: i32, hz: i32, loco: Locomotion) -> bool {
        !self.passable(hx, hz, loco, Layer::Units)
    }

    /// Непроходима ли полуклетка, в которой лежит точка.
    pub fn blocked_at(&self, p: V2) -> bool {
        let (hx, hz) = half_cell_of(p);
        self.blocked_half(hx, hz)
    }

    /// [`Map::blocked_at`] для заданного способа передвижения.
    pub fn blocked_at_loco(&self, p: V2, loco: Locomotion) -> bool {
        let (hx, hz) = half_cell_of(p);
        self.blocked_half_loco(hx, hz, loco)
    }

    /// Ближайшая ПРОХОДИМАЯ полуклетка к точке — её ЦЕНТР. Сама точка
    /// проходима — возвращается как есть. `None` — в квадрате радиусом
    /// `max_r` полуклеток свободных нет.
    ///
    /// Зачем: движение ходит по полуклеткам и в непроходимую не ступает
    /// ([`crate::movement`]), поэтому цель, лежащая в занятой клетке, для
    /// юнита НЕДОСТИЖИМА — он упирается в стену и топчется. Такие цели у нас
    /// заводятся штатно: точка строителя после сдвига `gc_BuilderShift` может
    /// попасть внутрь собственного футпринта (у оригинала ровно так же — сдвиг
    /// на 0.5 наружу применяется БЕЗ повторной проверки коллизии,
    /// unit.script:9042-9057), а слот строя игрок кладёт куда угодно.
    /// Оригиналу это не мешает: там путь считает движок и юнит встаёт в
    /// ближайшей достижимой точке (`gc_statetag_move_idle`), после чего
    /// стройка стартует именно по «движение кончилось», а не по расстоянию
    /// (`_unit_TryBuild`, unit.script:9476-9479). Проекция цели — наш
    /// эквивалент этого «встал где смог».
    ///
    /// Порядок обхода детерминирован: кольца Чебышёва от точки, внутри —
    /// минимум по `(квадрат расстояния, hz, hx)`. Кольцо, следующее за первым
    /// удачным, досматривается: по прямой оно может оказаться ближе.
    pub fn nearest_free(&self, p: V2, max_r: i32) -> Option<V2> {
        self.nearest_free_loco(p, max_r, Locomotion::Land)
    }

    /// N-K111. Проверка центра группы по базовому тегу и приоритетам
    /// объектов. У здания 80, у стены 95 (refbuilding.prop:43,
    /// dmscript.global:86–92). Тег 1 обходит даже проверку объектов.
    /// squad.script:729–735, cossacks.exe:0x84a812–0x84a92f.
    fn group_cell_allowed(&self, x: i32, z: i32, loco: Locomotion) -> bool {
        let Some(i) = self.half_idx(x, z) else {
            return false;
        };
        let base = self.tags[i];
        if base == 1 {
            return true;
        }
        match loco {
            Locomotion::Land => base < TAG_STRETCHLAND && !self.wall_occupied(i),
            Locomotion::Ship => {
                base == TAG_WATER && self.occupied[i] == 0 && !self.wall_occupied(i)
            }
        }
    }

    /// onmousedown.inc:823, cossacks.exe:0x84a5b5–0x84a7cd.
    /// None оставляет исходные координаты. Радиус ограничивает поиск
    /// строго сверху, при неположительном радиусе берётся дальняя граница.
    pub(crate) fn project_group_center(&self, p: V2, radius: i32, loco: Locomotion) -> Option<V2> {
        let (x, z) = half_cell_of(p);
        if self.group_cell_allowed(x, z, loco) {
            return Some(p);
        }
        // За картой отклоняется только клетка (0x84a7de–0x84a800).
        // После отказа 0x84a5ec ведёт к поиску. До первого пересечения
        // с картой все кольца целиком снаружи, их можно пропустить.
        let width = self.half_width();
        let height = self.half_height();
        let first = 1.max(-x).max(x - width + 1).max(-z).max(z - height + 1);
        let far = x.max(width - x).max(z).max(height - z);
        let limit = if radius > 0 { radius.min(far) } else { far };
        for r in first..limit {
            let mut best = None;
            let mut score = i32::MAX;
            // При равной оценке остаётся первый кандидат. См. порядок
            // сторон и строгие сравнения cossacks.exe:0x84a678–0x84a77e.
            for i in 0..=2 * r {
                let distance = (r - i).abs();
                if distance >= score {
                    continue;
                }
                let candidates = [
                    (x - r, z - r + i),
                    (x + r, z - r + i),
                    (x - r + i, z - r),
                    (x - r + i, z + r),
                ];
                for (hx, hz) in candidates {
                    if self.group_cell_allowed(hx, hz, loco) {
                        best = Some(half_cell_center(hx, hz));
                        score = distance;
                        break;
                    }
                }
            }
            if best.is_some() {
                return best;
            }
        }
        None
    }

    /// [`Map::nearest_free`] для заданного способа передвижения.
    pub fn nearest_free_loco(&self, p: V2, max_r: i32, loco: Locomotion) -> Option<V2> {
        self.nearest_free_where(p, max_r, loco, |_| true)
    }

    pub(crate) fn nearest_free_where(
        &self,
        p: V2,
        max_r: i32,
        loco: Locomotion,
        mut allowed: impl FnMut(V2) -> bool,
    ) -> Option<V2> {
        let (px, pz) = half_cell_of(p);
        if self.half_idx(px, pz).is_some() && !self.blocked_half_loco(px, pz, loco) && allowed(p) {
            return Some(p);
        }
        let mut best: Option<(Fx, i32, i32)> = None;
        let mut found_at = i32::MAX;
        let mut r = 1;
        while r <= max_r && r <= found_at.saturating_add(1) {
            for dz in -r..=r {
                for dx in -r..=r {
                    if dx.abs() != r && dz.abs() != r {
                        continue; // внутренность кольца уже просмотрена
                    }
                    let (hx, hz) = (px + dx, pz + dz);
                    if self.half_idx(hx, hz).is_none() || self.blocked_half_loco(hx, hz, loco) {
                        continue;
                    }
                    let center = half_cell_center(hx, hz);
                    if !allowed(center) {
                        continue;
                    }
                    let d2 = (center - p).len_sq();
                    if best.is_none_or(|(bd, bz, bx)| (d2, hz, hx) < (bd, bz, bx)) {
                        best = Some((d2, hz, hx));
                        found_at = found_at.min(r);
                    }
                }
            }
            r += 1;
        }
        best.map(|(_, hz, hx)| half_cell_center(hx, hz))
    }

    /// ТАЙЛ целиком: занят, если непроходима хотя бы одна из четырёх его
    /// полуклеток. Огрублённый взгляд — для отображения и для потребителей,
    /// которые выбирают тайл (точка сдачи ресурсов). Движение и поиск пути
    /// ходят по полуклеткам: [`Map::blocked_half`].
    pub fn is_blocked(&self, tx: i32, ty: i32) -> bool {
        self.tile_any(tx, ty, |m, hx, hz| m.blocked_half(hx, hz))
    }

    /// То же без учёта зданий — только рельеф.
    pub fn is_terrain_blocked(&self, tx: i32, ty: i32) -> bool {
        self.tile_any(tx, ty, |m, hx, hz| match m.half_idx(hx, hz) {
            None => true,
            Some(i) => !tag_passable(m.tags[i], Locomotion::Land),
        })
    }

    fn tile_any(&self, tx: i32, ty: i32, f: impl Fn(&Self, i32, i32) -> bool) -> bool {
        if self.idx(tx, ty).is_none() {
            return true;
        }
        let (hx0, hz0) = (tx * HALF_PER_TILE, ty * HALF_PER_TILE);
        (0..HALF_PER_TILE).any(|dz| (0..HALF_PER_TILE).any(|dx| f(self, hx0 + dx, hz0 + dz)))
    }

    /// Пометить/снять непроходимость ЦЕЛОГО тайла (все четыре полуклетки, оба
    /// слоя) — удобство сценариев и тестов, у оригинала аналога нет.
    pub fn set_blocked(&mut self, tx: i32, ty: i32, b: bool) {
        if self.idx(tx, ty).is_none() {
            return;
        }
        let tag = if b { TAG_TERRAIN } else { TAG_NONE };
        for dz in 0..HALF_PER_TILE {
            for dx in 0..HALF_PER_TILE {
                self.set_tag_both(tx * HALF_PER_TILE + dx, ty * HALF_PER_TILE + dz, tag);
            }
        }
    }

    // ---- Занятость зданиями --------------------------------------------

    /// Счётчик зданий на полуклетке (для тестов и инвариантов). Стены считает
    /// вместе со зданиями: снаружи это «сколько объектов накрыло клетку».
    pub fn occupancy_half(&self, hx: i32, hz: i32) -> u8 {
        self.half_idx(hx, hz).map_or(0, |i| {
            self.occupied[i].saturating_add(self.occupied_wall.get(i).copied().unwrap_or(0))
        })
    }

    /// Максимум счётчика по четырём полуклеткам тайла.
    pub fn occupancy(&self, tx: i32, ty: i32) -> u8 {
        if self.idx(tx, ty).is_none() {
            return 0;
        }
        let (hx0, hz0) = (tx * HALF_PER_TILE, ty * HALF_PER_TILE);
        let mut m = 0;
        for dz in 0..HALF_PER_TILE {
            for dx in 0..HALF_PER_TILE {
                m = m.max(self.occupancy_half(hx0 + dx, hz0 + dz));
            }
        }
        m
    }

    /// Изменить счётчик зданий на полуклетке. Насыщение: валидация постановки
    /// пересечений футпринтов не допускает, поэтому больше единицы счётчик в
    /// норме не бывает. `wall = true` — писать в счётчик СТЕН (тег 95).
    pub(crate) fn add_occupancy_tagged(&mut self, hx: i32, hz: i32, delta: i8, wall: bool) {
        let Some(i) = self.half_idx(hx, hz) else {
            return;
        };
        if wall && self.occupied_wall.len() != self.occupied.len() {
            self.occupied_wall = vec![0; self.occupied.len()];
        }
        let slot = if wall {
            &mut self.occupied_wall[i]
        } else {
            &mut self.occupied[i]
        };
        *slot = if delta >= 0 {
            slot.saturating_add(delta as u8)
        } else {
            slot.saturating_sub(delta.unsigned_abs())
        };
    }

    /// То же для обычного здания (тег 80) — удобство тестов карты.
    #[cfg(test)]
    pub(crate) fn add_occupancy(&mut self, hx: i32, hz: i32, delta: i8) {
        self.add_occupancy_tagged(hx, hz, delta, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_center_checks_base_and_objects_separately() {
        let mut map = Map::open(32, 32);
        let p = V2::new(
            Fx::from_num(10) + Fx::ONE / 8,
            Fx::from_num(10) + Fx::ONE / 3,
        );
        for (tag, land, water) in [
            (TAG_BUILDING, true, false),
            (TAG_STRETCHLAND, false, false),
            (TAG_WATER, false, true),
            (TAG_WALL, false, false),
            (1, true, true),
        ] {
            map.set_tag_both(20, 20, tag);
            for (loco, allowed) in [(Locomotion::Land, land), (Locomotion::Ship, water)] {
                assert_eq!(map.project_group_center(p, 1, loco), allowed.then_some(p));
            }
        }
        map.set_tag_both(20, 20, TAG_NONE);
        map.add_occupancy(20, 20, 1);
        assert_eq!(map.project_group_center(p, -1, Locomotion::Land), Some(p));
        map.set_tag_both(20, 20, TAG_WATER);
        assert!(!map.group_cell_allowed(20, 20, Locomotion::Land));
        assert!(!map.group_cell_allowed(20, 20, Locomotion::Ship));
        map.set_tag_both(20, 20, TAG_NONE);
        map.add_occupancy_tagged(20, 20, 1, true);
        assert!(!map.group_cell_allowed(20, 20, Locomotion::Land));
        map.set_tag_both(20, 20, 1);
        assert!(map.group_cell_allowed(20, 20, Locomotion::Land));
        assert!(map.group_cell_allowed(20, 20, Locomotion::Ship));
    }

    #[test]
    fn group_center_uses_first_successful_ring_and_exclusive_limit() {
        let mut map = Map::open(32, 32);
        for z in 0..map.half_height() {
            for x in 0..map.half_width() {
                map.set_tag_both(x, z, TAG_TERRAIN);
            }
        }
        let p = half_cell_center(32, 32);
        assert_eq!(map.project_group_center(p, -1, Locomotion::Land), None);
        map.set_tag_both(49, 32, TAG_NONE);
        assert_eq!(
            map.project_group_center(p, -1, Locomotion::Land),
            Some(half_cell_center(49, 32))
        );
        assert_eq!(map.project_group_center(p, 7, Locomotion::Land), None);
        assert_eq!(map.project_group_center(p, 17, Locomotion::Land), None);
        assert_eq!(
            map.project_group_center(V2::from_int(-1, 0), -1, Locomotion::Land),
            Some(half_cell_center(49, 32))
        );
        map.set_tag_both(19, 19, TAG_NONE);
        map.set_tag_both(20, 18, TAG_NONE);
        assert_eq!(
            map.project_group_center(half_cell_center(20, 20), -1, Locomotion::Land),
            Some(half_cell_center(19, 19))
        );
    }

    /// N-K111. Сдвиг центра от передней кромки на 5.4 тайла при
    /// развороте на обеих границах карты. onmousedown.inc:823,848–855.
    #[test]
    fn group_center_outside_map_searches_back_to_both_edges() {
        let mut map = Map::open(128, 128);
        let shift = crate::formation::px(32) * 9;
        let z = Fx::from_num(7) + Fx::from_num(21) / 40;
        let left = V2::new(-shift, z);
        let right = V2::new(Fx::from_num(128) - Fx::DELTA + shift, z);
        for (p, cell) in [(left, 0), (right, 255)] {
            assert_eq!(map.project_group_center(p, 11, Locomotion::Land), None);
            for radius in [12, 16, -1] {
                assert_eq!(
                    map.project_group_center(p, radius, Locomotion::Land),
                    Some(half_cell_center(cell, 15))
                );
            }
        }
        for z in 0..map.half_height() {
            for x in 0..map.half_width() {
                map.set_tag_both(x, z, TAG_TERRAIN);
            }
        }
        assert_eq!(map.project_group_center(left, -1, Locomotion::Land), None);
        assert_eq!(map.project_group_center(right, -1, Locomotion::Land), None);
    }

    /// N-K111 §2.5. Вход проверки группы парома после обработки кисти.
    /// Один корабль, шаг 4·0.8·radius (group.script:134–142,
    /// unit.script:2036–2045, dmscript.global:172,669).
    #[test]
    fn ferry_group_center_projects_distant_input_to_shore() {
        let mut map = Map::open(64, 64);
        for z in 0..map.half_height() {
            for x in 0..64 {
                map.set_tag_both(x, z, TAG_WATER);
            }
        }
        let dir = V2::from_int(1, 0);
        let visual = half_cell_center(88, 40);
        let pitch = crate::formation::pitch_px(crate::formation::px(70));
        let shift = dir.scale(crate::formation::px(pitch) / 2);
        let p = visual - shift;
        assert_eq!(half_cell_of(p), (84, 40));
        assert_eq!(map.project_group_center(p, 21, Locomotion::Ship), None);
        let q = map.project_group_center(p, -1, Locomotion::Ship).unwrap();
        assert_eq!(q, half_cell_center(63, 40));
        // onmousedown.inc:825–843, writemove.inc:85–92. Перед разбросом
        // единственное место после возврата сдвига совпадает с Q.
        let front = (visual - q).norm();
        assert_eq!(front, dir);
        let anchor = q + shift;
        assert_eq!(anchor.x, Fx::from_num(33) + Fx::from_num(85) / 100);
        assert_eq!(
            crate::formation::slot(anchor, front, pitch, 1, 1, (0, 0), false),
            q
        );
    }

    /// §5.4 спеки: слои независимы. Тег в слое зданий не мешает юниту, и
    /// наоборот.
    #[test]
    fn layers_are_independent() {
        let mut m = Map::open(4, 4);
        m.set_tag(4, 4, Layer::Buildings, TAG_TERRAIN);
        assert!(!m.blocked_half(4, 4), "слой зданий юниту не мешает");
        assert_eq!(m.tag(4, 4, Layer::Units), TAG_NONE);

        let mut m = Map::open(4, 4);
        m.set_tag(4, 4, Layer::Units, TAG_LANDBORDER);
        assert!(m.blocked_half(4, 4));
        assert_eq!(
            m.tag(4, 4, Layer::Buildings),
            TAG_NONE,
            "берег в слое зданий не появляется — на нём строят порт"
        );

        // А занятость зданием видна в обоих слоях.
        let mut m = Map::open(4, 4);
        m.add_occupancy(4, 4, 1);
        assert_eq!(m.tag(4, 4, Layer::Units), TAG_BUILDING);
        assert_eq!(m.tag(4, 4, Layer::Buildings), TAG_BUILDING);
        m.add_occupancy(4, 4, -1);
        assert_eq!(m.tag(4, 4, Layer::Units), TAG_NONE);
    }
}
