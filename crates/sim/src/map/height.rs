//! Рельеф: высоты по вершинам, вывод коллизии из уклона и воды, генерация
//! высот из маски, прибрежное сглаживание и водные поля (гладь).

use super::consts::{
    shore_smooth_lerp, shore_smooth_max_h, shore_smooth_power, slope_axis, slope_diag,
    SHORE_SMOOTH_PASSES, SHORE_SMOOTH_RADIUS,
};
use super::*;

impl Map {
    /// Высота вершины тайловой решётки. Индексы клампятся в карту, иначе у
    /// границы читался бы мусор.
    ///
    /// **Клампинг — наше допущение.** Раньше здесь стояла ссылка
    /// «texturemap.inc:59-60 клампит `ix`/`iy`» — она не по адресу: там
    /// клампятся индексы МАСКИ (`gMapMask[ix,iy]`), а высоты соседей разбор
    /// уклона читает `GetHeightData(realx±1, realy±1)` (texturemap.inc:76-80)
    /// без всякого клампа. Что `GetHeightData` возвращает за краем карты, из
    /// скриптов не видно.
    pub fn height_at_vertex(&self, vx: i32, vy: i32) -> Fx {
        let x = vx.clamp(0, self.width as i32) as usize;
        let y = vy.clamp(0, self.height as i32) as usize;
        self.heights[y * (self.width as usize + 1) + x]
    }

    /// Задать высоту вершины; вне карты — молча ничего.
    pub fn set_height(&mut self, vx: i32, vy: i32, h: Fx) {
        if vx < 0 || vy < 0 || vx > self.width as i32 || vy > self.height as i32 {
            return;
        }
        let i = vy as usize * (self.width as usize + 1) + vx as usize;
        self.heights[i] = h;
    }

    /// Высота в произвольной точке — билинейно по четырём вершинам тайла
    /// (допущение 2 модуля: чем считает `RayCastHeight`, из скриптов не
    /// видно).
    pub fn height_at(&self, p: V2) -> Fx {
        let vx = p.x.floor().to_num::<i32>();
        let vy = p.y.floor().to_num::<i32>();
        let fx = p.x - p.x.floor();
        let fy = p.y - p.y.floor();
        let h00 = self.height_at_vertex(vx, vy);
        let h10 = self.height_at_vertex(vx + 1, vy);
        let h01 = self.height_at_vertex(vx, vy + 1);
        let h11 = self.height_at_vertex(vx + 1, vy + 1);
        let top = h00 + (h10 - h00) * fx;
        let bot = h01 + (h11 - h01) * fx;
        top + (bot - top) * fy
    }

    // ---- Вывод коллизии из рельефа (этап генерации карты) --------------

    /// Непроходимость из уклона (texturemap.inc:63-129). Перепад между
    /// соседними по оси вершинами больше `cDiff1 = 0.5` красит тегом 101
    /// четыре полуклетки вокруг вершины; по диагонали порог `cDiff2 = 0.55`
    /// и красятся четыре полуклетки «вправо-вниз». Пишется в ОБА слоя
    /// (`bLayer = True`).
    pub fn apply_slope_collision(&mut self) {
        self.apply_mask_collision(&HeightMask::default());
    }

    /// Вода И уклон одним проходом по вершинам — в точности внешний цикл
    /// `texturemap.inc:55-133`.
    ///
    /// # Почему это ОДИН проход, а не два
    ///
    /// В скрипте вода и уклон красятся внутри одной итерации по вершине:
    /// сначала четыре вызова водой (`:81-87`), сразу за ними — четыре ветви
    /// уклона (`:88-133`). Порядок наблюдаем на береговом обрыве: вершина,
    /// у которой сработал уклон, красит клетку тегом 101, а следующая по
    /// обходу водная вершина может ту же клетку перекрасить в 87. Разложи мы
    /// это на два прохода («вся вода, потом весь уклон»), победитель на шве
    /// оказался бы другим — и корабль либо прошёл бы там, где не должен,
    /// либо наоборот.
    ///
    /// Пустая маска ([`HeightMask::default`]) даёт чистый уклон — этим
    /// пользуется [`Map::apply_slope_collision`].
    pub fn apply_mask_collision(&mut self, mask: &HeightMask) {
        for vy in 0..=self.height as i32 {
            for vx in 0..=self.width as i32 {
                let h = self.height_at_vertex(vx, vy);
                // Вода: `gMapMask[ix,iy].b > 0` и `height < cWaterHeight`
                // (texturemap.inc:68-87). Ветка `bWaterShore` оригинала
                // (`height < cWaterShoreHeight`) коллизию НЕ пишет — она
                // нужна только текстурам, поэтому её здесь нет.
                if mask.blue_for_cell(vx, vy, self.width, self.height) > 0 && h < water_height() {
                    self.paint_quad(vx, vy, -1, TAG_WATER);
                }
                let lh = self.height_at_vertex(vx - 1, vy);
                let rh = self.height_at_vertex(vx + 1, vy);
                let th = self.height_at_vertex(vx, vy - 1);
                let bh = self.height_at_vertex(vx, vy + 1);
                let rbh = self.height_at_vertex(vx + 1, vy + 1);
                // Все четыре осевые проверки красят ОДИН и тот же квадрат
                // (texturemap.inc:88-116) — это не огрубление разбора, в
                // скрипте у всех четырёх ветвей один набор клеток.
                if (h - lh).abs() > slope_axis()
                    || (h - rh).abs() > slope_axis()
                    || (h - th).abs() > slope_axis()
                    || (h - bh).abs() > slope_axis()
                {
                    self.paint_quad(vx, vy, -1, TAG_TERRAIN);
                }
                if (bh - rh).abs() > slope_diag() || (h - rbh).abs() > slope_diag() {
                    self.paint_quad(vx, vy, 1, TAG_TERRAIN);
                }
            }
        }
    }

    // ---- Высоты и вода из маски местности ------------------------------

    /// Полный пласт `GenerateMap` для случайной карты: высоты из маски →
    /// прибрежное сглаживание → водные поля → коллизия (вода + уклон) →
    /// заливка карманов → полоса берега.
    ///
    /// Порядок — оригинала: `generatemap.inc:552-578` (высоты),
    /// `:598-644` (сглаживание), `:646-709` (водные поля), `:770-779` →
    /// `texturemap.inc:53-176` (коллизия и карманы), и уже после всей
    /// генерации `dogenerate.inc:2068` (`_misc_SetShoresCollision`).
    ///
    /// **Чего здесь НЕТ и почему.** Общего сглаживания всей карты
    /// (`_misc_SmoothTerrainCustom(..., 4, 0.5, 0.01, 100)`,
    /// generatemap.inc:606). Оно и не должно гоняться: у оригинала этот
    /// проход идёт ДО постановки рельефа (`:606` против
    /// dogenerate.inc:1743), то есть по высотам одной только маски, а те все
    /// `h = -1.1·b/255 <= 0`, при том что окно прохода `[0.01, 100]` лежит
    /// ЦЕЛИКОМ выше нуля — ни одной вершины он не трогает. Высоты рельефа
    /// поднимаются позже и под этот проход уже не попадают
    /// (`docs/design/f1-terrain.md` §7а). Сам рельеф кладёт
    /// [`Map::stand_pattern`] (`sim::map::stamp`, кирпич N-K86).
    pub fn generate_terrain(&mut self, mask: &HeightMask) {
        self.apply_mask_heights(mask);
        self.smooth_heights_near_water(mask);
        self.build_water_fields(mask);
        self.apply_mask_collision(mask);
        self.fill_pockets();
        self.set_shores_collision();
    }

    /// Высоты вершин из маски (generatemap.inc:552-578). Вершина `(W, y)`
    /// берёт пиксель столбца `W-1` — это `ClampInt` оригинала (`:562-563`).
    pub fn apply_mask_heights(&mut self, mask: &HeightMask) {
        for vy in 0..=self.height as i32 {
            for vx in 0..=self.width as i32 {
                let b = mask.blue_for_cell(vx, vy, self.width, self.height);
                // Красный канал масок поставки пуст (см. `height_from_mask`),
                // поэтому класс рельефа всегда `None`.
                self.set_height(vx, vy, height_from_mask(0, b, MaskTerrain::None));
            }
        }
    }

    /// Прибрежное сглаживание высот: 3 прохода по всем вершинам, у которых в
    /// радиусе 2 тайла есть ГЛУБОКАЯ вода (`gMapMask.water = cBWater`, то
    /// есть `B = 255`), `_misc_SmoothTerrainCustom(x, y, 1, 0.35, 0.5, -100,
    /// -0.01)` (generatemap.inc:612-640).
    pub fn smooth_heights_near_water(&mut self, mask: &HeightMask) {
        if mask.is_empty() {
            return;
        }
        let (w, h) = (self.width as i32, self.height as i32);
        for _ in 0..SHORE_SMOOTH_PASSES {
            for vy in 0..=h {
                for vx in 0..=w {
                    if self.near_deep_water(mask, vx, vy) {
                        self.smooth_vertex(vx, vy);
                    }
                }
            }
        }
    }

    /// Есть ли глубокая вода в квадрате радиуса [`SHORE_SMOOTH_RADIUS`]
    /// вокруг клетки (generatemap.inc:621-634; индексы там клампятся в
    /// карту, поэтому у края окно сжимается, а не выходит наружу — это
    /// делает [`HeightMask::blue_for_cell`]).
    fn near_deep_water(&self, mask: &HeightMask, vx: i32, vy: i32) -> bool {
        let r = SHORE_SMOOTH_RADIUS;
        for ny in vy - r..=vy + r {
            for nx in vx - r..=vx + r {
                if mask.is_deep_water(nx, ny, self.width, self.height) {
                    return true;
                }
            }
        }
        false
    }

    /// `_misc_SmoothTerrainCustom` с параметрами прибрежного прохода
    /// (generatemap.inc:218-245):
    ///
    /// ```text
    /// z1 = (lt+rt)/2;  z2 = (lb+rb)/2
    /// res = h + ((z1+z2)/2 - h)/power
    /// res = Lerp(h, res, lerp)
    /// ```
    ///
    /// Соседи — ЧЕТЫРЕ ДИАГОНАЛЬНЫХ, осевых в формуле нет. Условие
    /// `(x>minx) and (x<mapwidth div 2) and (y>miny) and (y<mapwidth div 2)`
    /// (`:227`) — это «вершина не на краю карты»; у нас край это `0` и `W`.
    /// Оригинал меряет ОБЕ оси шириной карты, что верно только для квадратной
    /// карты — в лобби она всегда квадратная (`genMapSize` один на обе
    /// стороны, donewgame.inc:42-49), поэтому расхождения нет.
    fn smooth_vertex(&mut self, vx: i32, vy: i32) {
        if vx <= 0 || vy <= 0 || vx >= self.width as i32 || vy >= self.height as i32 {
            return;
        }
        let h = self.height_at_vertex(vx, vy);
        if h > shore_smooth_max_h() {
            return;
        }
        let lt = self.height_at_vertex(vx - 1, vy - 1);
        let rt = self.height_at_vertex(vx + 1, vy - 1);
        let lb = self.height_at_vertex(vx - 1, vy + 1);
        let rb = self.height_at_vertex(vx + 1, vy + 1);
        if h == lt && h == rt && h == lb && h == rb {
            return;
        }
        let z1 = (lt + rt) / 2;
        let z2 = (lb + rb) / 2;
        let res = h + ((z1 + z2) / 2 - h) / shore_smooth_power();
        self.set_height(vx, vy, h + (res - h) * shore_smooth_lerp());
    }

    /// Водные поля 2×2 тайла (generatemap.inc:651-679): поле водное, если
    /// хоть у одного его пикселя маски `b > 0` и он не белый (белым цвет уже
    /// занулён при скане, см. [`HeightMask::new`]).
    ///
    /// **Внутренний цикл захватывает соседний ряд** — у оригинала он идёт
    /// `for y := wmy*2 to Min((wmy+1)*2, mapheight-1)`, то есть по ТРЁМ
    /// строкам (`wmy*2`, `+1`, `+2`), последняя из которых принадлежит уже
    /// следующему полю. Ошибка на единицу (generatemap.inc:656-657)
    /// перенесена буквально: мокрый тайл помечает не только своё поле, но и
    /// соседние сверху и слева, отчего пятно глади шире воды на одно поле по
    /// каждой стороне.
    pub fn build_water_fields(&mut self, mask: &HeightMask) {
        let (w, h) = (self.width as i32, self.height as i32);
        let (fw, fh) = self.water_field_dims();
        for fy in 0..fh {
            for fx in 0..fw {
                let mut wet = false;
                'cell: for y in fy * WATER_FIELD_SIZE..=((fy + 1) * WATER_FIELD_SIZE).min(h - 1) {
                    for x in fx * WATER_FIELD_SIZE..=((fx + 1) * WATER_FIELD_SIZE).min(w - 1) {
                        if mask.blue_for_cell(x, y, self.width, self.height) > 0 {
                            wet = true;
                            break 'cell;
                        }
                    }
                }
                let i = (fy * fw + fx) as usize;
                self.water_fields[i] = wet;
            }
        }
    }

    /// Размер решётки водных полей: `ceil(W/2) × ceil(H/2)`.
    pub fn water_field_dims(&self) -> (i32, i32) {
        (
            field_span(self.width) as i32,
            field_span(self.height) as i32,
        )
    }

    /// Водное ли поле `(fx, fy)` исходной решётки маски. Отдельные поля
    /// оазисов не кратны шагу этой решётки, их даёт [`Self::stamp_water_fields`].
    pub fn is_water_field(&self, fx: i32, fy: i32) -> bool {
        let (fw, fh) = self.water_field_dims();
        if fx < 0 || fy < 0 || fx >= fw || fy >= fh {
            return false;
        }
        self.water_fields[(fy * fw + fx) as usize]
    }

    /// Дополнительные поля гладкой воды из поставленных штампов.
    pub fn stamp_water_fields(&self) -> &[StampWaterField] {
        &self.stamp_waters
    }

    /// Гладь в точке. При наложении полей верхнее первым попадает под луч.
    pub fn water_surface_at(&self, p: V2) -> Option<Fx> {
        let (tx, tz) = Self::tile_of(p);
        let mut y = self
            .is_water_field(
                tx.div_euclid(WATER_FIELD_SIZE),
                tz.div_euclid(WATER_FIELD_SIZE),
            )
            .then(water_field_y_offset);
        if self.stamp_waters.is_empty() || self.idx(tx, tz).is_none() {
            return y;
        }
        // Диапазон поля полуоткрытый, как у обычной сетки. Отсекаем все
        // строки, которые заведомо не пересекают точку запроса.
        let half = Fx::from_num(WATER_FIELD_SIZE) / 2;
        let first = self.stamp_waters.partition_point(|w| w.z <= p.y - half);
        for w in &self.stamp_waters[first..] {
            if w.z > p.y + half {
                break;
            }
            if p.x >= w.x - half && p.x < w.x + half {
                y = Some(y.map_or(w.y, |prev| prev.max(w.y)));
            }
        }
        y
    }

    /// Высота ПОВЕРХНОСТИ в точке — наш `RayCastWater` (`unit.script:7550-7551`,
    /// та же пара строк в выборе ствола `:6336-6337`):
    ///
    /// ```text
    /// if (not RayCastWater(tx, tz, dstHeight)) then // is water, then ty is water height
    ///    dstHeight := RayCastHeight(tx, tz);
    /// ```
    ///
    /// Над водой берётся ГЛАДЬ, а не дно: луч бьёт по водному мешу и, попав,
    /// кладёт в `dstHeight` его уровень; только промах по воде роняет луч на
    /// рельеф. Наш аналог меша — решётка ВОДНЫХ ПОЛЕЙ ([`Map::is_water_field`],
    /// клетка [`WATER_FIELD_SIZE`] × 2 тайла, `cWaterFieldSize`,
    /// `generatemap.inc:649`): её рождает тот же генератор, что и меш
    /// оригинала. У оазисов добавляются поля со своей опорой и высотой.
    ///
    /// Разница наблюдаема: дно озера из маски уходит до −1.1 тайла
    /// (`map::mask_water_height`) против глади −0.5
    /// ([`water_field_y_offset`], `generatemap.inc:688`), а бонус дальности в
    /// обстреле точки идёт с коэффициентом 2 (`:7552`) — полтора тайла разницы
    /// высоты дали бы три тайла лишней дальности и сдвинули бы окно выбора
    /// ствола, где clamp'а нет вовсе (`:6339`).
    pub fn surface_height_at(&self, p: V2) -> Fx {
        self.water_surface_at(p)
            .unwrap_or_else(|| self.height_at(p))
    }

    /// `RayCastWater(x, z, height)` как ПРЕДИКАТ: попал ли луч в водный меш
    /// (`doexplode.inc:20`, `doexplodecustom.inc:22`). Тот же критерий, что у
    /// [`Map::surface_height_at`], — решётка водных полей.
    ///
    /// Оригинал гасит признак, если точка взрыва ВЫШЕ глади
    /// (`py > waterheight + 0.0025`, `doexplode.inc:22`); у нашего снаряда
    /// высоты нет вовсе ([`crate::projectile::Projectile`] хранит только
    /// `V2`), поэтому проверка не переносится — это структурный долг ядра, а
    /// не выбор (`docs/design/m4-explosions.md` §2).
    pub fn is_water_at(&self, p: V2) -> bool {
        self.water_surface_at(p).is_some()
    }

    /// Водных полей всего (для клиента и тестов).
    pub fn water_field_count(&self) -> usize {
        self.water_fields.iter().filter(|f| **f).count() + self.stamp_waters.len()
    }

    /// Четыре полуклетки у вершины: `dir = -1` — «влево-вверх»
    /// (`(0,0), (-.5,-.5), (-.5,0), (0,-.5)`), `dir = 1` — «вправо-вниз».
    fn paint_quad(&mut self, vx: i32, vy: i32, dir: i32, tag: u8) {
        let (hx, hz) = (vx * HALF_PER_TILE, vy * HALF_PER_TILE);
        for (dx, dz) in [(0, 0), (dir, dir), (dir, 0), (0, dir)] {
            self.set_tag_both(hx + dx, hz + dz, tag);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eps() -> Fx {
        Fx::ONE / 1000
    }

    /// §5.2 спеки: уклон рождает стену. Порог по оси — 0.5 (строго больше),
    /// по диагонали — 0.55.
    #[test]
    fn slope_over_threshold_makes_wall() {
        // Ровно на пороге — ещё проходимо.
        let mut m = Map::open(6, 6);
        m.set_height(3, 3, slope_axis());
        m.apply_slope_collision();
        assert!(
            !m.blocked_half(6, 6),
            "перепад ровно 0.5 стеной не считается"
        );

        // Порог + eps — четыре полуклетки вокруг вершины (3,3) заняты.
        let mut m = Map::open(6, 6);
        m.set_height(3, 3, slope_axis() + eps());
        m.apply_slope_collision();
        for (hx, hz) in [(6, 6), (5, 5), (5, 6), (6, 5)] {
            assert!(
                m.blocked_half(hx, hz),
                "полуклетка ({hx},{hz}) обязана стать стеной"
            );
            assert_eq!(m.tag(hx, hz, Layer::Units), TAG_TERRAIN);
            assert_eq!(
                m.tag(hx, hz, Layer::Buildings),
                TAG_TERRAIN,
                "уклон пишется в оба слоя"
            );
        }
        // Соседняя вершина видит тот же перепад и красит свой квадрат:
        // свободной обязана остаться клетка через одну от «шва».
        assert!(!m.blocked_half(9, 9));
    }

    /// §5.2, диагональная ветка: `|h(x,y+1) - h(x+1,y)| > 0.55` красит
    /// квадрат «вправо-вниз» от вершины (texturemap.inc:118-128). Высоты
    /// подобраны так, чтобы сработала ТОЛЬКО диагональ: перепад по каждой
    /// оси равен половине диагонального и порога 0.5 не берёт.
    #[test]
    fn diagonal_slope_threshold() {
        let half_gap = slope_diag() / 2;
        let mut m = Map::open(6, 6);
        m.set_height(2, 3, half_gap);
        m.set_height(3, 2, -half_gap);
        m.apply_slope_collision();
        assert!(
            !m.blocked_half(4, 4),
            "диагональ ровно 0.55 стеной не считается"
        );

        let mut m = Map::open(6, 6);
        m.set_height(2, 3, half_gap + eps());
        m.set_height(3, 2, -half_gap - eps());
        m.apply_slope_collision();
        // Вершина (2,2): bh = h(2,3), rh = h(3,2) → (0,0),(+1,+1),(+1,0),(0,+1).
        for (hx, hz) in [(4, 4), (5, 5), (5, 4), (4, 5)] {
            assert!(
                m.blocked_half(hx, hz),
                "диагональ обязана занять ({hx},{hz})"
            );
        }
        assert!(
            !m.blocked_half(3, 3),
            "осевой порог не взят — «влево-вверх» чисто"
        );
    }

    /// Высоты: билинейная интерполяция внутри тайла (допущение 2).
    #[test]
    fn bilinear_height_inside_tile() {
        let mut m = Map::open(4, 4);
        m.set_height(1, 1, Fx::ZERO);
        m.set_height(2, 1, Fx::from_num(2));
        m.set_height(1, 2, Fx::ZERO);
        m.set_height(2, 2, Fx::from_num(2));
        // Середина ребра (1..2, y=1) — ровно 1.
        let mid = V2::new(Fx::from_num(3) / 2, Fx::ONE);
        assert_eq!(m.height_at(mid), Fx::ONE);
        // В вершине — её собственная высота.
        assert_eq!(m.height_at(V2::from_int(2, 1)), Fx::from_num(2));
        // Вне карты высота клампится к краю, а не паникует.
        assert_eq!(m.height_at(V2::from_int(-3, -3)), Fx::ZERO);
    }

    // ---- Маска местности: высоты, вода, берег --------------------------

    /// Маска 320-подобного вида из ASCII: цифра — десятки байта B
    /// (`0` = 0, `9` = 230, `#` = 255), точка = 0.
    fn mask_from_ascii(rows: &[&str]) -> HeightMask {
        let (w, h) = (rows[0].len() as u32, rows.len() as u32);
        let mut blue = Vec::with_capacity((w * h) as usize);
        for row in rows {
            assert_eq!(row.len() as u32, w);
            for c in row.chars() {
                blue.push(match c {
                    '.' => 0,
                    '#' => 255,
                    d if d.is_ascii_digit() => (d as u8 - b'0') * 25,
                    other => panic!("неизвестный символ маски {other}"),
                });
            }
        }
        HeightMask::new(w, h, blue)
    }

    /// §3.5 `mapgen-resources.md`: высота вершины из пикселя маски
    /// (generatemap.inc:567-574). Проверяются ДВА пикселя, как просит планка
    /// data: глубокая вода `B = 255` и половинный берег `B = 128`.
    #[test]
    fn height_formula_matches_generatemap() {
        let tol = Fx::ONE / 10_000;
        // R = 0 (маски поставки), значит h = -1.1 * b/255.
        let deep = height_from_mask(0, 255, MaskTerrain::None);
        assert!(
            (deep + Fx::from_num(11) / 10).abs() < tol,
            "B=255 даёт ровно cWaterHeight = -1.1, получено {deep}"
        );
        let half = height_from_mask(0, 128, MaskTerrain::None);
        let want = -(Fx::from_num(11) / 10) * Fx::from_num(128) / 255;
        assert!((half - want).abs() < tol, "B=128: {half} против {want}");
        assert_eq!(height_from_mask(0, 0, MaskTerrain::None), Fx::ZERO);

        // Полная форма с рельефом: hwater умножается на (1 + fr*3.5), сверху
        // ложится hterrain. Плато при fr=1, fb=0 — ровно cPlateauHeight.
        let plateau = height_from_mask(255, 0, MaskTerrain::Plateau);
        assert!((plateau - plateau_height()).abs() < tol);
        // fr=1, fb=1: hwater = -1.1*4.5 = -4.95, плюс плато 2.964.
        let both = height_from_mask(255, 255, MaskTerrain::Plateau);
        let want = -(Fx::from_num(11) / 10) * (Fx::from_num(9) / 2) + plateau_height();
        assert!((both - want).abs() < tol, "{both} против {want}");
        assert_eq!(MaskTerrain::of_red(255), MaskTerrain::Plateau);
        assert_eq!(MaskTerrain::of_red(112), MaskTerrain::Hill);
        assert_eq!(MaskTerrain::of_red(48), MaskTerrain::Ravine);
        assert_eq!(MaskTerrain::of_red(0), MaskTerrain::None);
    }

    /// Порог воды: тег 87 появляется при `b > 0` И `h < -0.25`
    /// (texturemap.inc:30, 82-87), то есть при **`B >= 58`**. Проверяем ровно
    /// вокруг порога: B = 57 — ещё суша, B = 58 — уже вода.
    #[test]
    fn water_threshold_is_blue_58() {
        // -0.25 / -1.1 * 255 = 57.95, значит целочисленный порог — B >= 58.
        // В `mapgen-resources.md` §3.5 он одно время был записан как
        // «B > 58» (округление); спека исправлена по этому расчёту.
        for (b, wet) in [
            (0u8, false),
            (23, false),
            (57, false),
            (58, true),
            (255, true),
        ] {
            let mut m = Map::open(6, 6);
            let mask = HeightMask::new(6, 6, vec![b; 36]);
            m.apply_mask_heights(&mask);
            m.apply_mask_collision(&mask);
            assert_eq!(
                m.tag(6, 6, Layer::Units) == TAG_WATER,
                wet,
                "B = {b}: ожидалась вода = {wet}, тег {}",
                m.tag(6, 6, Layer::Units)
            );
            // Вода пишется в ОБА слоя (MapDrawCollision(.., True)).
            if wet {
                assert_eq!(m.tag(6, 6, Layer::Buildings), TAG_WATER);
            }
        }
    }

    /// Полный пласт на маске «озеро в середине»: вода непроходима, вокруг неё
    /// полоса берега 109/110 шириной `gc_WaterBorderSize = 3` полуклетки,
    /// суша вдалеке чиста, водные поля покрывают озеро.
    #[test]
    fn lake_mask_gives_water_shore_and_fields() {
        let mut m = Map::open(24, 24);
        let mut rows = vec![".".repeat(24); 24];
        for row in rows.iter_mut().take(18).skip(6) {
            *row = format!("{}{}{}", ".".repeat(6), "#".repeat(12), ".".repeat(6));
        }
        let refs: Vec<&str> = rows.iter().map(|s| s.as_str()).collect();
        let mask = mask_from_ascii(&refs);
        m.generate_terrain(&mask);

        // Середина озера (вершина 12 → полуклетка 24) — вода в слое зданий:
        // там нельзя ни ходить, ни строить, но корабль пройдёт.
        assert_eq!(m.tag(24, 24, Layer::Buildings), TAG_WATER);
        assert!(!m.passable(24, 24, Locomotion::Land, Layer::Units));
        assert!(m.passable(24, 24, Locomotion::Ship, Layer::Units));

        // Полоса берега: суша вплотную к воде — 109.
        let shore = (0..m.half_height())
            .flat_map(|hz| (0..m.half_width()).map(move |hx| (hx, hz)))
            .filter(|(hx, hz)| m.tag(*hx, *hz, Layer::Units) == TAG_LANDBORDER)
            .count();
        assert!(shore > 0, "полоса берега 109 обязана появиться");
        // Дальний угол карты — чистая суша.
        assert_eq!(m.tag(1, 1, Layer::Units), TAG_NONE);
        assert!(!m.blocked_half(1, 1));

        // Водные поля покрывают озеро 12×12 тайлов = 6×6 полей.
        assert!(
            m.water_field_count() >= 36,
            "водных полей {} — мало",
            m.water_field_count()
        );
        assert!(m.is_water_field(6, 6), "поле в середине озера — водное");
        assert!(!m.is_water_field(0, 0), "угол карты сухой");
        assert_eq!(water_field_y_offset() * 2, -Fx::ONE);
    }

    /// **Прибрежное сглаживание — это пляжеделатель, и УЗКУЮ воду оно
    /// засыпает.** Замер на нашей же транскрипции: озеро 4 тайла шириной с
    /// резким краем после трёх проходов поднимается ВЫШЕ порога воды (профиль
    /// `0 0 0 0 +0.128 +0.353 +0.353 +0.128 0 0`), озеро 12 тайлов остаётся
    /// водой с пологим берегом (`-0.149 … -0.768`).
    ///
    /// Причина — множитель `lerp/power = 0.5/0.35 = 1.43 > 1`
    /// (generatemap.inc:637, формула `:238-241`): это over-relaxation, и он
    /// не просто усредняет, а перебрасывает вершину за среднее. Соседняя
    /// суша при этом не сглаживается вовсе (окно `h <= maxh = -0.01`), то
    /// есть служит неподвижной границей и тянет мелководье вверх.
    ///
    /// Практическое следствие, ради которого тест и написан: на масках типа
    /// «Реки» (`B` в среднем мал, глубокой воды 1.4 %,
    /// `docs/spec/mapgen-resources.md` §3.4) часть русел ОБЯЗАНА остаться
    /// проходимой сушей. Если однажды окажется, что в игре реки судоходны, —
    /// ошибка либо в чтении `Lerp`, либо в числе проходов, и искать надо
    /// здесь.
    #[test]
    fn shore_smoothing_fills_narrow_water() {
        let narrow = mask_from_ascii(&[
            "....####....",
            "....####....",
            "....####....",
            "....####....",
            "....####....",
            "....####....",
            "....####....",
            "....####....",
            "....####....",
            "....####....",
            "....####....",
            "....####....",
        ]);
        let mut m = Map::open(12, 12);
        m.generate_terrain(&narrow);
        assert_eq!(
            m.water_field_count(),
            18,
            "гладь воды по маске остаётся: она считается ДО высот"
        );
        let water = (0..m.half_width())
            .filter(|hx| m.tag(*hx, 12, Layer::Buildings) == TAG_WATER)
            .count();
        assert_eq!(water, 0, "узкую воду сглаживание подняло выше -0.25");
    }

    /// Сухая маска («Суша», `nowater2`: `B = 0` во всех пикселях) обязана
    /// дать РОВНО плоскую проходимую карту — ни воды, ни берега, ни высот.
    #[test]
    fn dry_mask_leaves_the_map_flat() {
        let mut m = Map::open(16, 16);
        m.generate_terrain(&HeightMask::flat(16, 16));
        assert_eq!(m.water_field_count(), 0);
        for hz in 0..m.half_height() {
            for hx in 0..m.half_width() {
                assert_eq!(m.tag(hx, hz, Layer::Units), TAG_NONE, "({hx},{hz})");
            }
        }
        assert_eq!(m.height_at_vertex(8, 8), Fx::ZERO);
    }

    /// Прибрежное сглаживание тянет берег ВНИЗ, к воде, и только вершины ниже
    /// `maxh = -0.01` (generatemap.inc:637): сухая вершина рядом с водой не
    /// трогается, мелкая — углубляется.
    #[test]
    fn shore_smoothing_only_touches_submerged_vertices() {
        // Столбец глубокой воды слева, дальше пологий берег.
        let rows = ["#8410", "#8410", "#8410", "#8410", "#8410"];
        let mask = mask_from_ascii(&rows);
        let mut m = Map::open(5, 5);
        m.apply_mask_heights(&mask);
        let before: Vec<Fx> = (0..=5).map(|vx| m.height_at_vertex(vx, 2)).collect();
        m.smooth_heights_near_water(&mask);
        let after: Vec<Fx> = (0..=5).map(|vx| m.height_at_vertex(vx, 2)).collect();
        assert_eq!(
            before[4], after[4],
            "сухая вершина (B=0, h=0) выше maxh = -0.01 и не сглаживается"
        );
        assert_ne!(before[2], after[2], "вершина берега обязана сгладиться");
        assert!(
            after[2] <= Fx::ZERO,
            "сглаживание не выносит берег выше нуля"
        );
    }

    /// Водные поля считаются по маске (`b > 0`), а не по высотам: пиксель
    /// `B = 10` даёт `h = -0.043` — выше порога воды `-0.25`, коллизии нет,
    /// а гладь есть. Это не описка: критерии у оригинала разные
    /// (generatemap.inc:666 против texturemap.inc:82).
    #[test]
    fn water_fields_follow_the_mask_not_the_collision() {
        let mut m = Map::open(8, 8);
        let mut blue = vec![0u8; 64];
        blue[2 * 8 + 2] = 10;
        let mask = HeightMask::new(8, 8, blue);
        m.generate_terrain(&mask);
        assert!(m.is_water_field(1, 1), "гладь по маске есть");
        assert!(
            !m.blocked_half(4, 4),
            "мелкая вода порога -0.25 не берёт — тега 87 нет"
        );
        // Полей ЧЕТЫРЕ, а не одно: внутренний цикл оригинала идёт до
        // `Min((wm+1)*2, map-1)` ВКЛЮЧИТЕЛЬНО, то есть захватывает первую
        // строку и первый столбец следующего поля. Ошибка на единицу
        // (generatemap.inc:656-657) перенесена буквально — из-за неё мокрый
        // пиксель помечает и то поле, в котором лежит, и три соседних сверху
        // и слева.
        assert_eq!(m.water_field_count(), 4);
    }

    /// Маска МЕНЬШЕ карты растягивается пересчётом
    /// `floor(x*srcW/mapW)` (generatemap.inc:409-410): пиксель маски 4×4
    /// накрывает 2×2 клетки карты 8×8.
    #[test]
    fn mask_smaller_than_map_is_stretched() {
        let mask = HeightMask::new(4, 4, {
            let mut b = vec![0u8; 16];
            // Пиксель (1,1) маски 4×4.
            b[5] = 255;
            b
        });
        assert_eq!(mask.blue_for_cell(2, 2, 8, 8), 255);
        assert_eq!(mask.blue_for_cell(3, 3, 8, 8), 255);
        assert_eq!(mask.blue_for_cell(4, 2, 8, 8), 0);
        // Клетка за краем карты клампится, а не выходит за массив.
        assert_eq!(mask.blue_for_cell(-5, 99, 8, 8), 0);
        // Маска БОЛЬШЕ карты (320 против 256) — сжатие тем же выражением.
        let big = HeightMask::new(8, 8, {
            let mut b = vec![0u8; 64];
            b[4 * 8 + 4] = 255;
            b
        });
        assert_eq!(big.blue_for_cell(2, 2, 4, 4), 255);
        assert_eq!(big.blue_for_cell(1, 1, 4, 4), 0);
    }
}
