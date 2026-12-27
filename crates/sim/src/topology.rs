//! Топология карты: РЕГИОНЫ (компоненты связности проходимых полуклеток,
//! отдельно суша/вода) и ОСТРОВА (буквальная заливка оригинала). Фундамент ИИ:
//! «до чего можно дойти своим ходом» и «на своём ли острове рудник».
//!
//! # Что перенесено и что нет (спека `docs/spec/topology.md`, разведка §11 A+D)
//!
//! Движковая топология оригинала (46 вызовов `Topology*`) исходников не имеет —
//! всё восстановлено с мест вызова (спека §11.0). По рекомендации разведки
//! (§12.3) перенесены два из трёх слоёв:
//!
//! * **регион** (вариант A) — компонента связности проходимых полуклеток по
//!   порогу `gc_top_TopologyPriority = 90` (`global:150`): проходимо
//!   `tag < 90 and tag <> gc_collisiontag_water(87)` для суши и `tag == 87` для
//!   воды. Порог 90, а не 70 — ВЫВОД спеки §4.5 из пары `(ctpoGreater, 85)` у
//!   кисти строя (`onmousedown.inc:576-595`); отмечен как ДОПУЩЕНИЕ (§11.4).
//!   Следствие порога 90: здания (тег 80) регион НЕ режут, стены (95) — режут
//!   (спека §4.5, тесты §13.6/§13.5);
//! * **остров** (вариант D) — БУКВАЛЬНО `_misc_BuildIslandsGrid`
//!   (`misc.script:5391-5460`): 8-связная заливка по
//!   `(tag < 90) and (tag <> 87)` (строка 5415). Единственная часть топологии с
//!   точным алгоритмом в скриптах — планка data. Сдвиг тега `+0.1` внутрь
//!   клетки (`:5412-5413`) у нас не нужен: мы читаем тег полуклетки по индексу
//!   напрямую, адресация уже совпадает с `_misc_PosToColGridIndices`.
//!
//! ЗОНЫ с графом (вариант B) живут ОТДЕЛЬНЫМ модулем [`crate::zones`] (кирпич
//! N-K27): зона строится ВНУТРИ региона и его же наследует, поэтому регионы
//! здесь остались заливкой полуклеток и переписаны не были. У оригинала
//! наоборот — регион там компонента графа зон (спека §4.4); результат тот же
//! (компонента связности), разбор — `docs/design/nk27-zone-graph.md` §1.
//!
//! # Derived-данные, не снапшот
//!
//! Топология — ЧИСТАЯ функция карты (`World::map`, которая в снапшоте), поэтому
//! в снапшот не идёт (как `flowfield.rs`): живёт в [`crate::world::Scratch`],
//! пересчитывается лениво при первом запросе и инвалидируется там же, где
//! сбрасывается кэш flow field (постройка/снос, ворота). ИИ ссылается на регион
//! ДЕТЕРМИНИРОВАННО, но пересчёт строго от `World` даёт бит-в-бит те же номера,
//! поэтому реджойн не расходится (нумерация — обход `hz` внешний, `hx`
//! внутренний, id по первому появлению непомеченной клетки).
//!
//! # Осознанные расхождения (разбор — `docs/design/m5-ai-topology.md`)
//!
//! 1. **Регионы суша/вода — раздельные пространства номеров**, а не единый граф
//!    зон оригинала, разделённый полосой берега. У нас land-регионы получают
//!    id `0..L`, water-регионы `L..L+W`, так что id никогда не пересекаются, и
//!    `same_region` сравнивает напрямую. На берегу это совпадает с оригиналом
//!    (полоса 109/110 непроходима для обоих порогов), см. тест
//!    `shore_separates_land_and_water`.
//! 2. **Острова пересчитываются от текущей карты**, а не «статичны после
//!    старта» (спека §4.6). Так делает и оригинал ПРИ ЗАГРУЗКЕ (`onloadfull`
//!    зовёт `BuildIslandsGrid` заново), и только так пересчёт остаётся
//!    детерминированным от `World` через реджойн. На карте без стен/зданий
//!    остров совпадает с сухопутным регионом по построению (тест
//!    `island_matches_land_region`), как требует спека §13.3.

use crate::cellmask::CellMask;
use crate::fx::{Fx, V2};
use crate::map::{half_cell_of, Map, TAG_WATER};

/// `gc_top_TopologyPriority = 90` (`global:150`) — порог тега для графа
/// зон/регионов. Проходимо, если тег СТРОГО меньше (аналогия из §4.5, вывод).
const TOPOLOGY_PRIORITY: u8 = 90;

/// «Нет региона/острова»: клетка непроходима (стена, вода для суши, берег,
/// край карты).
pub const NONE_REGION: u16 = u16::MAX;

/// Проходима ли полуклетка для СУШИ в смысле топологии: `tag < 90 and
/// tag <> 87` (`misc.script:5415`, порог `global:150`). Здание (80) проходимо,
/// стена (95) — нет.
pub(crate) fn land_passable(tag: u8) -> bool {
    tag < TOPOLOGY_PRIORITY && tag != TAG_WATER
}

/// Проходима ли полуклетка для ВОДЫ: ровно тег воды (`gc_TestPriorityOption_Water
/// = 'ctpoEqual'`, `global:94`; флот ходит по клеткам 87, спека §6.1).
pub(crate) fn water_passable(tag: u8) -> bool {
    tag == TAG_WATER
}

/// Регионы и острова карты. Пересчитывается из [`Map`]; равенство миров
/// игнорирует (derived, живёт в [`crate::world::Scratch`]).
#[derive(Clone, Debug, Default)]
pub struct Topology {
    /// Полуклеток по осям на момент постройки — для детекции устаревания.
    half_w: i32,
    half_h: i32,
    /// Построена ли под текущую карту. `false` → [`Topology::ensure`]
    /// пересчитает.
    built: bool,
    /// Регион полуклетки: land-регионы `0..land_count`, water-регионы
    /// `land_count..region_count`, [`NONE_REGION`] у непроходимой. Row-major
    /// `2W×2H`, адресация [`Map::half_idx`].
    region: Vec<u16>,
    /// Число land-регионов (граница между суша/вода в нумерации).
    land_count: u16,
    /// Всего регионов (суша + вода).
    region_count: u16,
}

impl Topology {
    /// Пометить недействительной: карта изменила проходимость (постройка/снос,
    /// ворота). Вызывать там же, где `FlowCache::clear`.
    pub fn invalidate(&mut self) {
        self.built = false;
    }

    /// Устарела ли под карту `map` (иная проходимость или размер).
    fn is_stale(&self, map: &Map) -> bool {
        !self.built || self.half_w != map.half_width() || self.half_h != map.half_height()
    }

    /// Пересчитать, если устарела. Идемпотентна.
    pub fn ensure(&mut self, map: &Map) {
        if self.is_stale(map) {
            self.rebuild(map);
        }
    }

    /// Полный пересчёт регионов и островов от карты.
    fn rebuild(&mut self, map: &Map) {
        let (w, h) = (map.half_width(), map.half_height());
        let cells = map.half_cells();
        self.half_w = w;
        self.half_h = h;

        // ---- Регионы: сначала суша (0..L), затем вода (L..L+W) ------------
        // Заливка спрашивает тег каждого соседа каждой клетки — девять
        // обращений к `Map::tag` на клетку, а он идёт по четырём массивам.
        // Маска отвечает битом и строится за один проход (см. [`CellMask`]).
        let mut land = CellMask::default();
        land.rebuild(map, land_passable);
        let mut water = CellMask::default();
        water.rebuild(map, water_passable);
        let mut region = vec![NONE_REGION; cells];
        let land_count = label_components(&land, w, h, &mut region, 0);
        let region_count = label_components(&water, w, h, &mut region, land_count);
        self.region = region;
        self.land_count = land_count;
        self.region_count = region_count;

        self.built = true;
    }

    /// Регион полуклетки; [`None`] если непроходима (стена, вода для суши,
    /// берег, край).
    pub fn region_at_cell(&self, hx: i32, hz: i32) -> Option<u16> {
        self.at(&self.region, hx, hz)
    }

    /// Регион точки (`_misc_GetRegionByPos`, `misc.script:5786-5791`).
    pub fn region_at(&self, pos: V2) -> Option<u16> {
        let (hx, hz) = half_cell_of(pos);
        self.region_at_cell(hx, hz)
    }

    /// Остров полуклетки (`_misc_GetIsland`, `misc.script:104-124`).
    ///
    /// Остров — ЭТО land-регион: заливка островов оригинала идёт по той же
    /// 8-связности и тому же предикату суши, что и разметка регионов, и
    /// давала побитово тот же массив (тест `island_matches_land_region`).
    /// Третья заливка карты и второй массив на 800 КБ были чистым дублем и
    /// платились на каждой постройке — теперь остров выводится из региона.
    pub fn island_at_cell(&self, hx: i32, hz: i32) -> Option<u16> {
        self.region_at_cell(hx, hz)
            .filter(|r| self.is_land_region(*r))
    }

    /// Остров точки.
    pub fn island_at(&self, pos: V2) -> Option<u16> {
        let (hx, hz) = half_cell_of(pos);
        self.island_at_cell(hx, hz)
    }

    fn at(&self, grid: &[u16], hx: i32, hz: i32) -> Option<u16> {
        if hx < 0 || hz < 0 || hx >= self.half_w || hz >= self.half_h {
            return None;
        }
        let v = grid[hz as usize * self.half_w as usize + hx as usize];
        (v != NONE_REGION).then_some(v)
    }

    /// «Тот же регион» по правилу `_unit_SameRegionExt` (`unit.script:263-268`):
    /// если ХОТЬ ОДИН регион неизвестен (`None`, что у оригинала `<0`), считаем
    /// совпавшими. Иначе — строгое равенство.
    pub fn same_region(a: Option<u16>, b: Option<u16>) -> bool {
        match (a, b) {
            (Some(x), Some(y)) => x == y,
            _ => true,
        }
    }

    /// Число регионов (суша + вода) — для тестов «здание не режет / ворота
    /// режут».
    pub fn region_count(&self) -> u16 {
        self.region_count
    }

    /// Число land-регионов (первые в нумерации).
    pub fn land_region_count(&self) -> u16 {
        self.land_count
    }

    /// Число островов (`gIslands.count`) — оно же число land-регионов.
    pub fn island_count(&self) -> u16 {
        self.land_count
    }

    /// Регион суши ли (id < числа land-регионов) — водные кластеры отсекаются.
    pub fn is_land_region(&self, region: u16) -> bool {
        region < self.land_count
    }

    /// Остров точки с поиском ближайшего в радиусе — БУКВАЛЬНО
    /// `_misc_GetIslandInRadius(x, z, rad)` (`misc.script:113-145`).
    ///
    /// Клетка точки на острове (`Result >= 0`, `:121`) — отдаём её остров, и
    /// поиск не начинается вовсе. Иначе перебирается квадрат `±2·rad`
    /// ПОЛУКЛЕТОК (`r := 2*rad`, `:124`) с проверкой границ
    /// `IsInRangeInt(i1, 0, 2*w-1)` (`:134`) и берётся клетка с МИНИМАЛЬНОЙ
    /// дистанцией до точки (`:136-141`).
    ///
    /// Три буквальности, за которыми стои́т наблюдаемое поведение:
    ///
    /// 1. дистанция меряется до УГЛА клетки `((i1-w)/2, (j1-h)/2)` (`:136`) —
    ///    это обратное преобразование `_misc_ColGridIndicesToPos`, а не центр
    ///    клетки; в наших осях (начало в углу карты, `terrain.md` §3.1) это
    ///    просто `(i1/2, j1/2)`;
    /// 2. сравнение строгое (`dist < minDist`, `:137`), а обход — `i` (X)
    ///    внешний, `j` (Z) внутренний (`:128-129`), поэтому при равных
    ///    дистанциях выигрывает клетка с меньшим `i`, затем с меньшим `j`;
    /// 3. `rad = 0` даёт `r = 0`, то есть окно из одной своей клетки: «искать
    ///    не дальше нуля» у оригинала не то же самое, что «не искать».
    ///
    /// Расхождение: мы сравниваем КВАДРАТЫ дистанций (порядок тот же,
    /// монотонно), потому что `fx_sqrt` тут не нужен ни для чего.
    pub fn island_in_radius(&self, pos: V2, rad: i32) -> Option<u16> {
        let (ix, iz) = half_cell_of(pos);
        if let Some(isl) = self.island_at_cell(ix, iz) {
            return Some(isl);
        }
        let r = 2 * rad; // `misc.script:124`
        let mut best: Option<(Fx, u16)> = None;
        for i in -r..=r {
            for j in -r..=r {
                let (i1, j1) = (ix + i, iz + j);
                let Some(isl) = self.island_at_cell(i1, j1) else {
                    continue;
                };
                let corner = V2::new(Fx::from_num(i1) / 2, Fx::from_num(j1) / 2);
                let d = (corner - pos).len_sq();
                if best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, isl));
                }
            }
        }
        best.map(|(_, isl)| isl)
    }

    /// Ближайшая к `pos` точка, лежащая в регионе `region`, в радиусе `rad`
    /// ТАЙЛОВ; `rad < 0` — без ограничения. Это
    /// `TopologyGetPositionInRegion(x, z, region, rad, outX, outZ)` (спека
    /// §3.4; единственный живой вызов — выбор позиции выстрела `FindSTP`,
    /// `unit.script:7787-7790`, где `rad := floor(radiusMax)+6`, то есть
    /// величина в тайлах, а `rad = -1` берут артиллерия, флот и стрельба по
    /// морской цели, `:7782-7785`).
    ///
    /// Алгоритма у оригинала нет (подсистема в движке, спека §11.0), поэтому
    /// перенесена только СЕМАНТИКА, а обход взят у соседней скриптовой функции
    /// того же вида — `_misc_GetIslandInRadius` (`misc.script:128-141`):
    /// квадратное окно `±2·rad` полуклеток, `i` (X) внешний, `j` (Z)
    /// внутренний, строгое `<` по дистанции. Отсюда те же правила ничьей.
    ///
    /// Допущения (§11.6 — единицы `PosSearchRadius` в оригинале не
    /// установлены):
    ///
    /// * точка уже в нужном регионе — возвращаем ЕЁ САМУ, а не центр клетки:
    ///   у оригинала `Result := True` и стрелок никуда не идёт;
    /// * иначе отдаём ЦЕНТР найденной полуклетки
    ///   ([`crate::map::half_cell_center`]) — ту же точку, в которую оригинал
    ///   снапит объекты (`floor(x*2)/2 + 0.25`, `player.script:1508-1522`);
    /// * дистанция — до центра клетки-кандидата (у островов оригинал меряет до
    ///   угла, но там результат — НОМЕР острова, а здесь координата, и угол
    ///   клетки может лежать уже в чужой клетке).
    pub fn position_in_region(&self, pos: V2, region: u16, rad: i32) -> Option<V2> {
        if self.region_at(pos) == Some(region) {
            return Some(pos);
        }
        let (ix, iz) = half_cell_of(pos);
        // `rad < 0` — без ограничения: окно накрывает всю карту.
        let (lo_x, hi_x, lo_z, hi_z) = if rad < 0 {
            (0, self.half_w - 1, 0, self.half_h - 1)
        } else {
            let r = 2 * rad;
            (ix - r, ix + r, iz - r, iz + r)
        };
        let mut best: Option<(Fx, V2)> = None;
        for hx in lo_x..=hi_x {
            for hz in lo_z..=hi_z {
                if self.region_at_cell(hx, hz) != Some(region) {
                    continue;
                }
                let c = crate::map::half_cell_center(hx, hz);
                let d = (c - pos).len_sq();
                if best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, c));
                }
            }
        }
        best.map(|(_, p)| p)
    }
}

/// Разметка компонент связности по предикату `passable`, 8-связно, начиная с
/// номера `start`. Возвращает следующий свободный номер. Обход `hz` внешний,
/// `hx` внутренний, id по первому появлению — детерминизм нумерации.
fn label_components(mask: &CellMask, w: i32, h: i32, out: &mut [u16], start: u16) -> u16 {
    let idx = |x: i32, z: i32| z as usize * w as usize + x as usize;
    let mut next = start;
    // Один элемент стека на горизонтальный отрезок. Помечаем сразу,
    // чтобы соседние строки не ставили тот же отрезок в стек повторно.
    let mut stack = Vec::new();
    for z0 in 0..h {
        for x0 in 0..w {
            let i0 = idx(x0, z0);
            if out[i0] != NONE_REGION || !mask.get(x0, z0) {
                continue;
            }
            let id = next;
            next += 1;
            let mark = |out: &mut [u16], x: i32, z: i32| {
                let mut left = x;
                let mut right = x;
                while left > 0 && mask.get(left - 1, z) {
                    left -= 1;
                }
                while right + 1 < w && mask.get(right + 1, z) {
                    right += 1;
                }
                out[idx(left, z)..=idx(right, z)].fill(id);
                (left, right, z)
            };
            stack.push(mark(out, x0, z0));
            while let Some((left, right, z)) = stack.pop() {
                // По одной клетке за концами для диагональных соседей
                // (8-связность, misc.script:5432-5451).
                for nz in [z - 1, z + 1] {
                    if nz < 0 || nz >= h {
                        continue;
                    }
                    let mut x = (left - 1).max(0);
                    let end = (right + 1).min(w - 1);
                    while x <= end {
                        if out[idx(x, nz)] == NONE_REGION && mask.get(x, nz) {
                            let run = mark(out, x, nz);
                            x = run.1 + 1;
                            stack.push(run);
                        } else {
                            x += 1;
                        }
                    }
                }
            }
        }
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{Layer, Map, TAG_LANDBORDER, TAG_TERRAIN, TAG_WATERBORDER};

    fn topo(map: &Map) -> Topology {
        let mut t = Topology::default();
        t.ensure(map);
        t
    }

    fn at(x: i32, z: i32) -> V2 {
        V2::new(Fx::from_num(x), Fx::from_num(z))
    }

    #[test]
    fn horizontal_runs_keep_diagonal_links_and_region_numbers() {
        let mut map = Map::open(4, 2);
        let rows = ["..#.#..#", "##.###.#", ".##.##.#", "####.##."];
        for (z, row) in rows.iter().enumerate() {
            for (x, tag) in row.bytes().enumerate() {
                if tag == b'#' {
                    map.set_tag_both(x as i32, z as i32, TAG_TERRAIN);
                }
            }
        }
        let regions = topo(&map);
        let n = NONE_REGION;
        assert_eq!(
            regions.region,
            [
                0, 0, n, 0, n, 1, 1, n, n, n, 0, n, n, n, 1, n, 2, n, n, 0, n, n, 1, n, n, n, n, n,
                0, n, n, 1,
            ]
        );
    }

    /// §13.1: адресация общая с картой. `region_at(pos)` даёт ту же клетку, что
    /// `half_idx(floor(2x), floor(2z))`; отрицательные координаты — `None`.
    #[test]
    fn addressing_matches_map_grid() {
        let map = Map::open(8, 8); // всё проходимо → один land-регион (id 0)
        let t = topo(&map);
        // Точка внутри тайла (3,4): полуклетка (6,8), центр клетки — тот же id.
        assert_eq!(t.region_at(at(3, 4)), Some(0));
        assert_eq!(t.region_at_cell(6, 8), Some(0));
        // Дробная координата не выводит за клетку.
        let p = V2::new(Fx::from_num(3) + Fx::ONE / 4, Fx::from_num(4) + Fx::ONE / 4);
        assert_eq!(t.region_at(p), Some(0));
        // Вне карты — None.
        assert_eq!(t.region_at(at(-1, 0)), None);
        assert_eq!(t.region_at_cell(-1, 0), None);
        assert_eq!(t.region_at_cell(100, 0), None);
    }

    /// §13.6: здание (тег 80) регион НЕ режет — порог 90 его пропускает.
    /// §13.5: стена (тег 95) режет — после её постройки регионов становится
    /// два, после сноса снова один.
    #[test]
    fn building_does_not_cut_wall_does() {
        let mut map = Map::open(8, 4);
        let base = topo(&map).region_count();
        assert_eq!(base, 1, "открытое поле — один регион");

        // Полоса зданий поперёк карты (столбец полуклеток hx=8): тег 80.
        for hz in 0..map.half_height() {
            map.add_occupancy(8, hz, 1);
        }
        assert_eq!(
            topo(&map).region_count(),
            1,
            "здание регион не режет (порог 90 пропускает тег 80)"
        );

        // Та же полоса СТЕНОЙ (тег 95) — режет надвое.
        let mut wmap = Map::open(8, 4);
        for hz in 0..wmap.half_height() {
            wmap.add_occupancy_tagged(8, hz, 1, true);
        }
        assert_eq!(topo(&wmap).region_count(), 2, "стена режет регион надвое");

        // Снос стены — снова один (пересчёт от текущей карты).
        for hz in 0..wmap.half_height() {
            wmap.add_occupancy_tagged(8, hz, -1, true);
        }
        assert_eq!(topo(&wmap).region_count(), 1, "снятие стены сливает регион");
    }

    /// §13.3: остров ≡ сухопутный регион на карте без стен — множества клеток
    /// совпадают (перекрёстная проверка A против буквального D).
    #[test]
    fn island_matches_land_region() {
        // Карта с водной полосой: два сухопутных массива + вода.
        let mut map = Map::open(10, 6);
        for hz in 0..map.half_height() {
            for hx in 9..=11 {
                map.set_tag_both(hx, hz, TAG_WATER);
            }
        }
        let t = topo(&map);
        // По каждой паре land-клеток: «в одном регионе» ⟺ «на одном острове».
        let cells: Vec<(i32, i32)> = (0..map.half_height())
            .flat_map(|z| (0..map.half_width()).map(move |x| (x, z)))
            .filter(|&(x, z)| t.region_at_cell(x, z).is_some())
            .collect();
        for &(ax, az) in &cells {
            for &(bx, bz) in &cells {
                let same_reg = t.region_at_cell(ax, az) == t.region_at_cell(bx, bz);
                let same_isl = t.island_at_cell(ax, az) == t.island_at_cell(bx, bz);
                assert_eq!(same_reg, same_isl, "({ax},{az})-({bx},{bz})");
            }
        }
        assert!(t.island_count() >= 2, "два берега — минимум два острова");
    }

    /// §13.4: полоса берега (109 суша / 110 вода) разделяет — ни одна клетка
    /// суши не в одном регионе с водой, а сами клетки берега — вне регионов.
    #[test]
    fn shore_separates_land_and_water() {
        let mut map = Map::open(12, 4);
        let hw = map.half_width();
        for hz in 0..map.half_height() {
            map.set_tag_both(10, hz, TAG_LANDBORDER); // берег со стороны суши
            map.set_tag_both(11, hz, TAG_WATERBORDER); // берег со стороны воды
            for hx in 12..hw {
                map.set_tag_both(hx, hz, TAG_WATER);
            }
        }
        let t = topo(&map);
        // Суша слева, вода справа — разные пространства номеров.
        let land = t.region_at(at(2, 1)).unwrap();
        let water = t.region_at_cell(hw - 1, 2).unwrap();
        assert_ne!(land, water);
        assert!(t.is_land_region(land) && !t.is_land_region(water));
        // Клетки полосы берега — непроходимы для обоих (теги 109/110 > 90).
        assert_eq!(t.region_at_cell(10, 1), None);
        assert_eq!(t.region_at_cell(11, 1), None);
    }

    /// §13.2: регион = достижимость. Сплошной барьер поперёк карты разводит
    /// регионы ⟺ flow field от цели за барьером не доводит юнита. Снятие
    /// барьера сливает регионы ⟺ путь появляется.
    #[test]
    fn region_equals_flowfield_reachability() {
        use crate::flowfield::FlowCache;
        let mut map = Map::open(12, 6);
        // Сплошная стена рельефа (тег 101) в столбце тайлов x=6.
        for ty in 0..map.height() as i32 {
            map.set_blocked(6, ty, true);
        }
        let a = at(2, 3); // слева
        let b = at(9, 3); // справа
        let t = topo(&map);
        assert_ne!(
            t.region_at(a),
            t.region_at(b),
            "барьер разводит A и B по регионам"
        );
        let mut flow = FlowCache::default();
        assert_eq!(
            flow.dir(&map, a, b),
            V2::ZERO,
            "flow field от B не доводит из A (недостижимо)"
        );

        // Пробить проход в барьере — регионы сливаются, путь появляется.
        map.set_blocked(6, 3, false);
        let t2 = topo(&map);
        assert_eq!(t2.region_at(a), t2.region_at(b), "проход слил регионы");
        let mut flow2 = FlowCache::default();
        assert_ne!(flow2.dir(&map, a, b), V2::ZERO, "путь через проход есть");
        // Остаток барьера (тайл 6,0) всё ещё стена рельефа: полуклетка (12,0).
        assert_eq!(map.tag(12, 0, Layer::Units), TAG_TERRAIN);
    }

    /// Карта 12×6 тайлов с водной полосой в полуклетках `hx = 10..=13`:
    /// слева суша (остров/регион A), справа суша (остров/регион B).
    fn two_shores() -> Map {
        let mut map = Map::open(12, 6);
        for hz in 0..map.half_height() {
            for hx in 10..=13 {
                map.set_tag_both(hx, hz, TAG_WATER);
            }
        }
        map
    }

    /// `_misc_GetIslandInRadius` (`misc.script:113-145`): клетка на острове —
    /// её остров и никакого поиска; клетка на воде — БЛИЖАЙШИЙ остров в
    /// квадрате `±2·rad` полуклеток; ничего не нашлось — `None`.
    #[test]
    fn island_in_radius_finds_nearest_shore() {
        let map = two_shores();
        let t = topo(&map);
        let left = t.island_at_cell(0, 0).expect("левый берег — остров");
        let right = t
            .island_at_cell(map.half_width() - 1, 0)
            .expect("правый берег — остров");
        assert_ne!(left, right, "берега разделены водой");

        // Точка на суше: остров свой, радиус не при чём (даже нулевой).
        let on_land = V2::new(Fx::from_num(1), Fx::from_num(1));
        assert_eq!(t.island_in_radius(on_land, 0), Some(left));

        // Точка на воде у ЛЕВОГО берега (полуклетка 10) — ближе левый остров.
        let near_left = crate::map::half_cell_center(10, 4);
        assert_eq!(t.island_at(near_left), None, "вода вне островов");
        assert_eq!(t.island_in_radius(near_left, 1), Some(left));
        // Симметрично у правого берега (полуклетка 13).
        let near_right = crate::map::half_cell_center(13, 4);
        assert_eq!(t.island_in_radius(near_right, 1), Some(right));

        // `rad = 0` — окно из одной своей клетки: на воде не найдётся ничего
        // (буквальность `r := 2*rad`, `misc.script:124`).
        assert_eq!(t.island_in_radius(near_left, 0), None);
    }

    /// Ничья в `_misc_GetIslandInRadius` разрешается порядком обхода:
    /// `i` (X) внешний, `j` (Z) внутренний, сравнение строгое (`:128-137`),
    /// поэтому побеждает меньший `i`. Проверяем на симметричной картинке:
    /// точка ровно посреди пролива равноудалена от обоих берегов, ответ —
    /// ЛЕВЫЙ остров.
    #[test]
    fn island_in_radius_tie_goes_to_lower_index() {
        let map = two_shores();
        let t = topo(&map);
        let left = t.island_at_cell(0, 0).unwrap();
        // Угол клетки 12 = 6.0; берега — клетки 9 (угол 4.5) и 14 (угол 7.0).
        // Точка 5.75 равноудалена от углов 4.5 и 7.0 ровно на 1.25.
        let mid = V2::new(Fx::from_num(23) / 4, Fx::from_num(1));
        assert_eq!(t.island_at(mid), None);
        assert_eq!(
            t.island_in_radius(mid, 2),
            Some(left),
            "ничья — за меньшим i (обход X внешний, строгое <)"
        );
    }

    /// §12.1 п. 3: `TopologyGetPositionInRegion` (`unit.script:7790`) — точка
    /// уже в регионе отдаётся как есть; иначе берётся ближайшая клетка ИМЕННО
    /// запрошенного региона, даже если рядом лежит клетка чужого.
    #[test]
    fn position_in_region_returns_nearest_cell_of_that_region() {
        let map = two_shores();
        let t = topo(&map);
        let left = t.region_at_cell(0, 0).unwrap();
        let right = t.region_at_cell(map.half_width() - 1, 0).unwrap();

        // Уже в регионе — та же точка, без снапа на центр клетки.
        let inside = V2::new(Fx::from_num(1) / 2, Fx::from_num(1) / 2);
        assert_eq!(t.position_in_region(inside, left, 4), Some(inside));

        // Стоя на воде у левого берега, просим ПРАВЫЙ регион: ответ — клетка
        // 14 (первая суша справа), а не ближайшая клетка 9 слева.
        let near_left = crate::map::half_cell_center(10, 4);
        let got = t.position_in_region(near_left, right, -1).expect("есть");
        assert_eq!(got, crate::map::half_cell_center(14, 4));
        // Тот же запрос про левый регион даёт клетку 9.
        assert_eq!(
            t.position_in_region(near_left, left, -1),
            Some(crate::map::half_cell_center(9, 4))
        );
    }

    /// Радиус режет: `rad` в ТАЙЛАХ, окно `±2·rad` полуклеток. С левого берега
    /// правый регион достижим только при радиусе, накрывающем пролив;
    /// `rad = -1` — без ограничения (`unit.script:7784-7785`).
    #[test]
    fn position_in_region_radius_limits_search() {
        let map = two_shores();
        let t = topo(&map);
        let right = t.region_at_cell(map.half_width() - 1, 0).unwrap();
        let from = crate::map::half_cell_center(6, 4); // 4 полуклетки до воды
        assert_eq!(
            t.position_in_region(from, right, 1),
            None,
            "окно ±2 полуклетки до правого берега не дотягивается"
        );
        assert_eq!(
            t.position_in_region(from, right, 4),
            Some(crate::map::half_cell_center(14, 4)),
            "окно ±8 полуклеток достаёт первую клетку правого берега"
        );
        assert_eq!(
            t.position_in_region(from, right, -1),
            Some(crate::map::half_cell_center(14, 4)),
            "-1 — без ограничения"
        );
        // Несуществующий регион — None при любом радиусе.
        assert_eq!(t.position_in_region(from, 250, -1), None);
    }

    /// `same_region` с правилом «неизвестный регион ⇒ тот же»
    /// (`unit.script:263-268`).
    #[test]
    fn same_region_rule() {
        assert!(Topology::same_region(None, None));
        assert!(Topology::same_region(Some(3), None));
        assert!(Topology::same_region(None, Some(7)));
        assert!(Topology::same_region(Some(5), Some(5)));
        assert!(!Topology::same_region(Some(5), Some(6)));
    }
}
