//! Генератор карты партии — РАСШИРЕННЫЙ ЧЕСТНЫЙ СРЕЗ (`sim.mapgen`).
//!
//! По решению спеки (`docs/spec/match-map.md` §7.3) генератор живёт ВНЕ
//! `crates/sim`, а его результат едет ДАННЫМИ в [`sim::Replay::nodes`]: так в
//! ядро не заезжает ни файловый ввод-вывод, ни `f64`, ни тригонометрия, а
//! переигровка реплея побитово повторяет карту (карта — это список узлов).
//! Здесь, в хосте, `f64` и тригонометрия разрешены: узлы всё равно
//! фиксируются в реплее один раз. Детерминизм требуется ОДНОМАШИННЫЙ: карту
//! генерирует только хост и рассылает узлами, а не пересчитывает каждый узел
//! (то же, что делает оригинал в режиме записи, §3.9).
//!
//! # Что сделано
//!
//! 1. **Окрестности каждой ЗАНЯТОЙ точки** (`match-map.md` §3.5, §3.6):
//!    расчистка площадки, кольцо-0 из трёх залежей (золото/железо/уголь) и
//!    домашние лес с камнем. Раскладка ДЕТЕРМИНИРОВАНА от сида и номера точки
//!    (`Rng`, пересеянный на каждую точку: окрестность игрока `i` есть функция
//!    сида и `i`, §3.1). Точки, никому не доставшиеся, кольца 0 и домашних
//!    ресурсов НЕ получают — как в оригинале (`CreateStartPoint` зовётся
//!    только для занятых, dogenerate.inc:1114, 1190, 1223).
//! 2. **Кольца шахт 1..N для ВСЕХ точек** (dogenerate.inc:1769-1770) по
//!    таблице расстояний [`RINGS_FEW`]/[`RINGS_MANY`]; число колец задаёт
//!    опция «Ресурсы» ([`sim::start::mine_rounds`]).
//! 3. **Леса и камни ПО ВСЕЙ КАРТЕ ШТАМПАМИ** (`_misc_SetupPatternsByType`,
//!    §3.7): двадцать вызовов групп в порядке оригинала, `needed =
//!    floor(площадь · частота)`, `trycount = floor(256 · (320²/площадь))`,
//!    частоты — от `prob*`, замеренных Монте-Карло по `gPatternMask`
//!    (`_misc_GetFreePatternMaskModifier`, misc.script:3878-3941). Каждый лес
//!    и каждая россыпь — ГОТОВЫЙ КУСОК КАРТЫ из `pattern.lib`
//!    ([`crate::stamps`]), а не диск случайных точек.
//! 4. **Рулетка и затухание частоты** (§3.4): паттерн выбирается броском по
//!    `Freq` группы, каждое успешное использование делит его на пять
//!    (`_misc_PatternIncreaseFreq`), и это состояние живёт всю генерацию.
//! 5. **Вода — арбитр расстановки.** `gPatternMask` набирается ИЗ КОЛЛИЗИИ
//!    готовой карты (`mapgen-resources.md` §3.6: texturemap.inc:184-196) плюс
//!    берег `height < cWaterShoreHeight` (dogenerate.inc:1568-1581). Ни лес,
//!    ни шахта в воду не попадут.
//! 6. **Залежь — тоже ШТАМП** (`mng_*`/`mni_*`/`mnc_*`, 8×10): та же рулетка,
//!    маска штампа в занятость, имя поставленного штампа — в узел, а его
//!    ресурсные объекты (ёлочки) — отдельными нодами. См. [`mine_block`].
//! 7. **Декор земли** — подорожник, ромашка, папоротник, кусты: 74 %
//!    содержимого групп полян (`ground-decor.md` §3). Он лежит в тех же
//!    штампах, что лес и камни, но ресурсом не становится и едет вторым
//!    списком [`MapObjects::decor`] в [`sim::Replay::decor`].
//!
//! # Что срезано ДОЛГОМ (не в этом обороте) — `m5-mapgen-buildings.md` §3
//!
//! * **Рельеф, болота, озёра, тайловые паттерны, кайма владений** (§3.8,
//!   §7.2) — высоты и визуал; из ресурсных групп мимо проходят только болота
//!   (`swamp_*`, ресурсов в таблице §3.7 у них нет).
//! * **Без Steam-копии** штампы синтезируются по замерам разведки
//!   ([`crate::stamps::synthetic`]) — статистика та, раскладка своя.

use data::patterns::{PatternDb, Stamp, STAMP_DECOR, STAMP_STONE};
use sim::decor::DecorObject;
use sim::economy::{ResourceNode, RES_COAL, RES_GOLD, RES_IRON, RES_STONE, RES_WOOD, STONE_HITS};
use sim::fx::Fx;
use sim::map::{water_shore_height, Layer, TAG_LANDBORDER, TAG_NONE};
use sim::rng::Rng;
use sim::{Map, V2};

use crate::stamps::Roulette;

/// Кайма карты, тайлы: низ/лево — 3, верх/право — 2 (несимметрично,
/// `dogenerate.inc:75`, `match-map.md` §3.2).
const BORDER_LO: i32 = 3;
const BORDER_HI: i32 = 2;

/// Центр эллипсов старта сдвинут на +2 по Z (`match-map.md` §3.5, §4).
const HOME_Z_SHIFT: f64 = 2.0;
/// Эллипс расчистки №1 `(rx, ry)` — площадка под базу (`dogenerate.inc:984`).
const CLEAR_PAD: (f64, f64) = (5.0, 7.0);
/// Эллипс №3 `(rx, ry)` — внешняя граница «расчищенной площадки»: он блокирует
/// дальнюю раскидку у базы (`dogenerate.inc:947`, `match-map.md` §8.4).
const CLEAR_OUTER: (f64, f64) = (22.0, 18.0);

/// Эллипс расчистки №2 `(rx, ry)` — после «каменного леса» (`dogenerate.inc:769`).
const CLEAR_MID: (f64, f64) = (12.0, 15.0);

/// `SetupStartingResources` (dogenerate.inc:720-978, `match-map.md` §3.5):
/// спираль поиска — 128 итераций по углу, на каждой 3 шага по радиусу.
const HOME_TRIES: u32 = 128;
const HOME_STEPS: u32 = 3;
/// Прирост радиуса за шаг спирали: `dst := mindst + RandomExt*span + (i+j)*0.5`.
const HOME_STEP: f64 = 0.5;

/// Семь видов леса, из которых блоки 3 и 5 выбирают бросок
/// `floor(RandomExt*7)` (dogenerate.inc:811-817, §3.5).
const HOME_FOREST_GROUPS: [&str; 7] = [
    "forests_pinefir_medium",
    "forests_spruce_medium",
    "forests_pine_medium",
    "forests_pinefir_big",
    "forests_spruce_big",
    "forests_pine_big",
    "forests_pine_big_2",
];

/// Пустынная замена [`HOME_FOREST_GROUPS`]: вместо семёрки `foreststype 0` —
/// бросок `floor(RandomExt*2)` из ДВУХ имён (dogenerate.inc:811-817 и
/// дословно повторённый `:894-900`).
///
/// Второе имя битое (`DESERT_RESOURCE_GROUPS`): половина бросков у пустынной
/// базы не даёт леса вовсе. Так работает оригинал.
const DESERT_HOME_FOREST_GROUPS: [&str; 2] = ["desert_forests_medium", "desert_forests_big"];

// ---- Кольца шахт (`SetupMines`, dogenerate.inc:522-717) -----------------

/// Расстояния колец `(base, span)` → `base + span·RandomExt`, тайлы, для
/// ветки «стартовых точек ≤ 4» (dogenerate.inc:639-645) И для «Маленькой»
/// карты 256 (`:595-601`).
///
/// **Тут убран баг оригинала** (`coverage/improvements.ron`
/// `mapgen-no-ring-hole`, решение владельца 14.08 «убери»). В ветке «≤ 4
/// точек, карта не 256» у `case i of` НЕТ ветки `i = 2`: перечислены `0, 1,
/// 3, 4, 5:continue`. Переменная `dst` объявлена в теле цикла по `i`
/// (`:537`), поэтому на втором кольце она либо ноль (шахта пытается встать в
/// самой стартовой точке, где всё занято), либо держит значение первого
/// кольца — в обоих чтениях игрок теряет кольцо целиком
/// (`docs/spec/match-map.md` §6.3).
///
/// Что это описка, а не замысел, видно из соседней ветки: на карте 256
/// (`:595-601`) `case` полный — `0:14+8r, 1:32+10r, 2:70+12r, 3:22+16r,
/// 4:continue`, то есть ТЕ ЖЕ ЧИСЛА без пропуска. Автор в ветке «≤ 4»
/// написал `3:` и `4:` там, где должны были стоять `2:` и `3:`. Мы берём
/// полную таблицу — и обе ветки становятся одной.
const RINGS_FEW: [(f64, f64); 4] = [(14.0, 8.0), (32.0, 10.0), (70.0, 12.0), (22.0, 16.0)];

/// То же для ветки «стартовых точек > 4» (dogenerate.inc:648-654). Здесь
/// `case` полный и дыры нет.
const RINGS_MANY: [(f64, f64); 4] = [(14.0, 6.0), (23.0, 10.0), (39.0, 9.0), (33.0, 9.0)];

/// Больше какого числа точек берётся «широкая» таблица: условие
/// `if (spcount<=4)` (dogenerate.inc:604).
const RINGS_FEW_MAX_POINTS: usize = 4;

/// Сторона «Маленькой» карты, тайлы (`mapsize = 3`, donewgame.inc:46).
///
/// Размер проверяется ПЕРВЫМ: `if (gMap.settings.gen.mapsize>2) then // tiny`
/// (dogenerate.inc:571), и только в его `else` идёт разбор по числу точек
/// (`:604`). То есть на карте 256 таблица [`RINGS_FEW`] действует при ЛЮБОМ
/// числе точек, а не только при `spcount <= 4`. Здесь же кольцо 2
/// отсчитывается от УГЛА карты (`:658-697`).
const TINY_MAP_SIDE: u32 = 256;

/// Номер кольца, которое на «Маленькой» карте считается от угла квадранта.
const CORNER_RING: usize = 2;

/// Отступ угловой точки отсчёта от края карты, тайлы: `±(maphW-24)`
/// (dogenerate.inc:669-689).
const CORNER_INSET: f64 = 24.0;

/// Попыток поставить залежь кольца — `trycount = 256` (dogenerate.inc:525).
const MINE_TRIES: u32 = 256;

/// Три вида залежей в порядке оригинала: `mng` золото, `mni` железо,
/// `mnc` уголь (dogenerate.inc:546-553).
const MINE_KINDS: [u8; 3] = [RES_GOLD, RES_IRON, RES_COAL];

/// Радиус диска занятости вокруг поставленного одиночного узла, тайлы — чтобы
/// две ноды не встали вплотную (замена габарита паттерна залежи 8×10, §4).
const NODE_CLEAR: i32 = 2;

/// `_misc_GetFreePatternMaskModifier` (misc.script:3878-3941): размеры пробных
/// квадратов и делители, дающие `probsmall/probmid/problarge/probhuge`.
/// Вызов — dogenerate.inc:1715, ДО расстановки рельефа, но ПОСЛЕ каймы, воды и
/// окрестностей стартовых точек.
const PROB_SIZES: [(i32, i64); 4] = [(12, 340), (16, 182), (24, 74), (29, 55)];
/// Прогонов на размер и попыток в прогоне (`:3884`, `:3893`): 4 × 32000 × 4
/// размера = 512 000 бросков пары координат.
const PROB_RUNS: u32 = 4;
const PROB_TRIES: u32 = 32_000;

/// Базовые частоты лесов, камней и полян (dogenerate.inc:1688-1693, 1727-1739),
/// «паттернов на тайл²» ДО умножения на `prob*`.
const FRS_BIG: f64 = 0.0009;
const FRS_MID: f64 = 0.0009;
const FRS_SMALL: f64 = 0.00054;
const STN1: f64 = 0.00016;
const STN2: f64 = 0.00012;
/// `plain := 0.0001/2` (`:1727`).
const PLAIN: f64 = 0.00005;

/// Частоты РЕЛЬЕФА по «Виду рельефа» — `case relieftype of`
/// (dogenerate.inc:1624-1650), «паттернов на тайл²» до умножения на
/// `problarge`: `(plt, mnt, hil)` для `relieftype` 0..4.
///
/// | тег | плато | горы | холмы |
/// |---|---|---|---|
/// | 0 | 0.000010 | 0.000020 | 0.000075 |
/// | 1 | 0.000020 | 0.000002 | 0.000125 |
/// | 2 | 0.000075 | 0.000075 | 0.000030 |
/// | 3 | 0.000055 | 0.000120 | 0.000050 |
/// | 4 | 0.000090 | 0.000035 | 0.000035 |
///
/// Блок `areamod` (`:1695-1709`, скобки Паскаля `{`…`}` на этих строках) в
/// оригинале ЗАКОММЕНТИРОВАН целиком, поэтому
/// поправки на свободную площадь здесь нет.
const RELIEF_FREQ: [(f64, f64, f64); 5] = [
    (0.000_010, 0.000_020, 0.000_075),
    (0.000_020, 0.000_002, 0.000_125),
    (0.000_075, 0.000_075, 0.000_030),
    (0.000_055, 0.000_120, 0.000_050),
    (0.000_090, 0.000_035, 0.000_035),
];

/// Сторона «эталонной» карты в формуле числа попыток
/// `trycount = floor(256·(320²/(W·H)))` (misc.script:3686-3704).
const TRY_BASE: f64 = 320.0;
const TRY_COUNT: f64 = 256.0;
/// Если `mapsizeoptimise < 1`, он ещё домножается на 0.65 (`:3702`).
const TRY_SHRINK: f64 = 0.65;

/// Поправка частот на размер карты: `640/((W+H)/2)` (dogenerate.inc:1718-1725).
const FREQ_REF_SIDE: f64 = 640.0;

/// `gPatternMask` — булев слой занятости на ТАЙЛЫ (не полуклетки), единственный
/// арбитр расстановки (`match-map.md` §3.2). Клетка вне карты считается занятой.
#[derive(Clone)]
struct TileMask {
    w: i32,
    h: i32,
    occ: Vec<bool>,
}

impl TileMask {
    fn new(w: i32, h: i32) -> Self {
        TileMask {
            w,
            h,
            occ: vec![false; (w * h) as usize],
        }
    }

    /// Маска по готовой карте — так её собирает оригинал к моменту
    /// расстановки (`docs/spec/mapgen-resources.md` §3.6):
    ///
    /// 1. `gPatternMask` ОБНУЛЯЕТСЯ и заполняется ИЗ СЛОЯ КОЛЛИЗИИ ЮНИТОВ:
    ///    тайл занят, если занята хоть одна из четырёх его полуклеток
    ///    (texturemap.inc:184-196) — сюда попадают вода, крутой уклон и
    ///    залитые карманы;
    /// 2. сверху докладывается берег: всё, где `GetHeightData < -0.1`
    ///    (`cWaterShoreHeight`, dogenerate.inc:1568-1581) — это МЕЛКОВОДЬЕ,
    ///    по которому ходить можно, а ставить лес и шахты нельзя;
    /// 3. кайма карты `r = 3` (`:1613`), несимметричная.
    ///
    /// # Развилка порядка: у нас берег покрашен РАНЬШЕ, чем у оригинала
    ///
    /// `gPatternMask` оригинал пересобирает внутри `TextureMap`
    /// (texturemap.inc:184-196), а `_misc_SetShoresCollision` зовёт много
    /// позже, уже после всей расстановки (dogenerate.inc:2068). У нас берег —
    /// часть `Map::generate_terrain`, то есть к этому моменту тегов 87 и 0 у
    /// береговой полосы уже нет: они перекрашены в 110 и 109.
    ///
    /// Восстанавливаем то, что видел бы оригинал, по правилу перекраски
    /// (`Map::set_shores_collision`: `87 → 110`, `0 → 109`):
    ///
    /// * **109 — свободно.** Это была ЧИСТАЯ СУША (тег 0); у оригинала она
    ///   для расстановки свободна, если только не попала под правило берега
    ///   по высоте.
    /// * **110 — ЗАНЯТО.** Это была ВОДА (тег 87), а любая полуклетка с
    ///   тегом 87 делает тайл занятым. Считать её свободной нельзя: правило
    ///   высоты пункта 2 её не подстрахует, потому что вода красится
    ///   квадрантом «влево-вверх» (`paint_quad(vx, vy, -1)`) — одна мокрая
    ///   вершина занимает ЧЕТЫРЕ тайла, — а высоту мы читаем по ОДНОЙ
    ///   вершине на тайл, и у краевого тайла с сухой левой-верхней вершиной
    ///   она молчит.
    ///
    /// Цена ошибки измерена: на полосах-реках шириной 6 с периодом 16 на
    /// 128×128 прежнее правило («110 свободна») теряло 21 тайл при
    /// горизонтальном берегу и 819 при вертикальном. Разброс — от порядка
    /// обхода в `Map::set_shores_collision` (внешний цикл по X, покраска по
    /// месту, misc.script:5170-5171), таблица и разбор — у теста
    /// `tests::water_border_tile_is_occupied` и в
    /// `docs/design/m4-water.md` §8 п. 4.
    fn from_map(map: &Map) -> Self {
        let (w, h) = (map.width() as i32, map.height() as i32);
        let mut mask = TileMask::new(w, h);
        for ty in 0..h {
            for tx in 0..w {
                let blocked = (0..2).any(|dz| {
                    (0..2).any(|dx| {
                        !matches!(
                            map.tag(tx * 2 + dx, ty * 2 + dz, Layer::Units),
                            TAG_NONE | TAG_LANDBORDER
                        )
                    })
                });
                // Берег: оригинал читает ОДНУ вершину `(x, y)` — левую
                // верхнюю тайла, потому что его цикл идёт по тем же индексам
                // (dogenerate.inc:1574-1578).
                let shore = map.height_at_vertex(tx, ty) < water_shore_height();
                if blocked || shore {
                    mask.mark(tx, ty);
                }
            }
        }
        mask.border(BORDER_LO, BORDER_HI);
        mask
    }

    fn idx(&self, tx: i32, ty: i32) -> Option<usize> {
        if tx < 0 || ty < 0 || tx >= self.w || ty >= self.h {
            None
        } else {
            Some((ty * self.w + tx) as usize)
        }
    }

    /// Свободна ли клетка (вне карты — НЕ свободна: паттерн за краем не встанет,
    /// `misc.script:3504`).
    fn free(&self, tx: i32, ty: i32) -> bool {
        self.idx(tx, ty).is_some_and(|i| !self.occ[i])
    }

    fn mark(&mut self, tx: i32, ty: i32) {
        if let Some(i) = self.idx(tx, ty) {
            self.occ[i] = true;
        }
    }

    /// Кайма карты (`_misc_FillPatternMaskMapBorder`, несимметрична: `lo`/`hi`).
    fn border(&mut self, lo: i32, hi: i32) {
        for ty in 0..self.h {
            for tx in 0..self.w {
                if tx < lo || ty < lo || tx >= self.w - hi || ty >= self.h - hi {
                    self.mark(tx, ty);
                }
            }
        }
    }

    /// Эллипс `j²/rx² + i²/ry² ≤ 1` (`_misc_FillPatternMaskElipse`,
    /// `dogenerate.inc:14-32`): помечает клетки внутри занятыми.
    fn clear_ellipse(&mut self, cx: f64, cy: f64, rx: f64, ry: f64) {
        let x0 = (cx - rx).floor() as i32;
        let x1 = (cx + rx).ceil() as i32;
        let y0 = (cy - ry).floor() as i32;
        let y1 = (cy + ry).ceil() as i32;
        for ty in y0..=y1 {
            for tx in x0..=x1 {
                let dx = (tx as f64 - cx) / rx;
                let dy = (ty as f64 - cy) / ry;
                if dx * dx + dy * dy <= 1.0 {
                    self.mark(tx, ty);
                }
            }
        }
    }

    /// `FreeCount(size)` (misc.script:3878-3927): среднее по [`PROB_RUNS`]
    /// прогонам числа НЕПЕРЕСЕКАЮЩИХСЯ квадратов `size×size`, которые удалось
    /// накидать [`PROB_TRIES`] случайными бросками в копию маски.
    ///
    /// Копия — своя на прогон: каждый удавшийся квадрат помечается занятым,
    /// поэтому величина близка к «сколько таких квадратов вообще влезет», а не
    /// к «доле свободных клеток». Именно эта величина потом делится на
    /// табличную константу и превращается в `prob*`.
    fn free_count(&self, size: i32, rng: &mut Rng) -> f64 {
        if self.w <= size || self.h <= size {
            return 0.0;
        }
        let mut total: u64 = 0;
        for _ in 0..PROB_RUNS {
            let mut copy = self.occ.clone();
            let mut count: u64 = 0;
            for _ in 0..PROB_TRIES {
                let x = rng.range((self.w - size) as u64) as i32;
                let y = rng.range((self.h - size) as u64) as i32;
                let free =
                    (y..y + size).all(|j| (x..x + size).all(|i| !copy[(j * self.w + i) as usize]));
                if free {
                    count += 1;
                    for j in y..y + size {
                        for i in x..x + size {
                            copy[(j * self.w + i) as usize] = true;
                        }
                    }
                }
            }
            total += count;
        }
        (total / u64::from(PROB_RUNS)) as f64
    }

    /// Диск радиуса `r` вокруг клетки — занятость под поставленный узел.
    fn mark_disc(&mut self, cx: i32, cy: i32, r: i32) {
        for dy in -r..=r {
            for dx in -r..=r {
                if dx * dx + dy * dy <= r * r {
                    self.mark(cx + dx, cy + dy);
                }
            }
        }
    }
}

/// Вход генератора: всё, что нужно знать про партию, чтобы разложить карту.
pub struct MapPlan<'a> {
    pub seed: u64,
    /// Карта уже с высотами, водой и берегом (`Map::generate_terrain`).
    pub map: &'a Map,
    /// Стартовые точки карты в мировых координатах.
    pub points: &'a [V2],
    /// Досталась ли точка игроку (`sim::start::assign_points_from_seed`).
    /// Короче `points` — недостающие считаются свободными.
    pub occupied: &'a [bool],
    /// «Ресурсы» 0..2, УЖЕ разыгранные
    /// ([`sim::start::resolve_resource_mines`]).
    pub mines_density: u8,
    /// `gen.season`, УЖЕ разыгранный ([`sim::start::resolve_season`]).
    ///
    /// Зима (`2`) последним шагом раскладки вырубает лиственные деревья
    /// ([`sim::season::apply_winter`], `dogenerate.inc:1971-1983`) — раскладка
    /// при этом остаётся ЛЕТНЕЙ.
    ///
    /// Пустыня (`3`) устроена иначе: `bDesert` (`dogenerate.inc:4`) подменяет
    /// ИМЕНА ГРУПП паттернов перед выбором списка, и потому меняет саму
    /// раскладку. В генераторе объектов таких мест четыре — залежи
    /// ([`setup_mines`], `:552-553`), домашние блоки
    /// ([`setup_starting_resources`], `:733-902`), рельеф ([`setup_relief`],
    /// `:1747-1753`) и раскидка по карте ([`scatter`], `:1780-1832`). Ни
    /// координат, ни числа попыток, ни порядка проходов пустыня не трогает
    /// (`docs/spec/mapgen-desert.md` §3.2).
    pub season: i8,
    /// `gen.relieftype` 0..4, УЖЕ разыгранный
    /// ([`sim::start::resolve_relief_type`]): от него зависят частоты гор,
    /// плато и холмов (dogenerate.inc:1624-1650).
    pub relief_type: u8,
    /// Каталог штампов лесов и камней ([`crate::stamps::load`]): настоящий из
    /// `pattern.lib` либо синтетический.
    pub patterns: &'a PatternDb,
}

impl MapPlan<'_> {
    fn is_occupied(&self, i: usize) -> bool {
        self.occupied.get(i).copied().unwrap_or(false)
    }

    /// `bDesert` оригинала (dogenerate.inc:4).
    fn is_desert(&self) -> bool {
        sim::season::is_desert(self.season)
    }

    /// «Маленькая» карта — `if (gMap.settings.gen.mapsize>2)`
    /// (dogenerate.inc:571; `mapsize = 3` → 256 тайлов, donewgame.inc:46).
    fn is_tiny_map(&self) -> bool {
        self.map.width() == TINY_MAP_SIDE
    }

    /// Таблица расстояний колец.
    ///
    /// Порядок проверок — оригинала: СНАЧАЛА размер карты
    /// (dogenerate.inc:571), и только в его `else` — число точек (`:604`).
    /// Значит на карте 256 действует [`RINGS_FEW`] при ЛЮБОМ числе точек:
    /// шесть игроков на «Маленькой» получают `32+10r` и `70+12r`, а не
    /// `23+10r` и `39+9r`.
    fn ring_table(&self) -> &'static [(f64, f64); 4] {
        if !self.is_tiny_map() && self.points.len() > RINGS_FEW_MAX_POINTS {
            &RINGS_MANY
        } else {
            &RINGS_FEW
        }
    }

    /// Отсчитывается ли кольцо `i` от угла карты. Условие оригинала
    /// `if (i=2) and (spcount<=4) and (gMap.settings.gen.mapsize>2)`
    /// (dogenerate.inc:658) — здесь оба сомножителя стоят вместе, поэтому
    /// шесть игроков на «Маленькой» карте берут таблицу [`RINGS_FEW`], но
    /// угловой отсчёт им не достаётся.
    fn corner_ring(&self, i: usize) -> bool {
        i == CORNER_RING && self.points.len() <= RINGS_FEW_MAX_POINTS && self.is_tiny_map()
    }
}

/// Что генератор кладёт на карту: рубимые и добываемые узлы плюс ДЕКОР земли
/// ([`sim::decor`]) — трава, кусты и папоротник из тех же штампов.
///
/// Два списка, а не один, потому что вещи разные: узел добывается, занимает
/// клетку решётки окружения и умирает, а декор ни того, ни другого, ни
/// третьего не умеет (`docs/spec/ground-decor.md` §5). В штампе они лежат
/// вперемешку, и разводит их вид объекта ([`data::patterns::STAMP_DECOR`]).
#[derive(Default)]
pub struct MapObjects {
    /// Деревья, камни, залежи — то, за чем ходит крестьянин.
    pub nodes: Vec<ResourceNode>,
    /// Трава и кусты: ни ресурса, ни коллизии, ни хитов.
    pub decor: Vec<DecorObject>,
    /// Сколько объектов вырубил зимний проход ([`sim::season::apply_winter`]).
    /// Летом ноль. Нужен только для строки лога хоста: карта уже без них.
    pub frozen: usize,
    /// Сколько узлов убрал пост-проход «два объекта в одной точке»
    /// ([`sim::mapfix::dedup_objects_in_one_point`]). Тоже только для лога:
    /// карта уже без них.
    pub deduped: usize,
    /// Каждый поставленный штамп В ПОРЯДКЕ ПОСТАНОВКИ. Из него [`apply_stamps`]
    /// кладёт на карту поле высот и печёную коллизию — то, что у оригинала
    /// делает сам `StandPattern` в момент постановки
    /// ([`sim::map::stamp`], `docs/spec/terrain-relief.md` §3.2 п. 6).
    pub stamps: Vec<StampPlacement>,
}

/// Поставленный штамп: индекс в [`PatternDb::stamps`] и клетка постановки.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StampPlacement {
    pub stamp: u32,
    pub tx: i32,
    pub ty: i32,
}

/// Положить на карту рельеф всех поставленных штампов: поле высот, шов и
/// печёную коллизию, В ТОМ ЖЕ ПОРЯДКЕ, в каком штампы вставали.
///
/// Отдельным проходом, а не внутри [`generate_objects`], по одной причине:
/// раскладка объектов читает карту (вода, берег, занятость) и не должна
/// видеть свои же изменения раньше времени — у оригинала маска штампов
/// `gPatternMask` тоже отдельный массив, а `_misc_CheckStandPattern` высот не
/// смотрит вовсе (`terrain-relief.md` §5.5). Порядок внутри списка сохранён,
/// поэтому результат тот же, что при укладке на лету.
pub fn apply_stamps(map: &mut Map, db: &PatternDb, list: &[StampPlacement]) {
    for p in list {
        if let Some(s) = db.stamp(p.stamp) {
            map.stand_pattern(s, p.tx, p.ty);
        }
    }
}

/// Расширенный срез генератора: залежи колец, домашние лес с камнем и
/// раскидка по всей карте. Порядок обхода — по возрастанию индекса точки
/// (детерминизм, §7.4).
pub fn generate_objects(plan: &MapPlan) -> MapObjects {
    let mut mask = TileMask::from_map(plan.map);
    let mut out = MapObjects::default();
    // Частоты паттернов — ОДНО состояние на всю генерацию: успех делит `Freq`
    // группы на пять, и пересевы ГПСЧ его не сбрасывают (§3.4).
    let mut roulette = Roulette::new(plan.patterns);

    // Сегмент A: окрестности каждой ЗАНЯТОЙ точки (пересев на точку — §3.1).
    for (i, point) in plan.points.iter().enumerate() {
        if !plan.is_occupied(i) {
            continue;
        }
        // Умножение на нечётную константу разводит потоки соседних точек, как
        // `SetRandomKey(randkey1); for j:=0 to i+8 do RandomExt` у оригинала.
        let mut rng = Rng::new(
            plan.seed
                .wrapping_add((i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)),
        );
        let px = point.x.to_num::<f64>();
        let py = point.y.to_num::<f64>();

        // Расчистка №1 (5×7, центр (px, py+2)).
        mask.clear_ellipse(px, py + HOME_Z_SHIFT, CLEAR_PAD.0, CLEAR_PAD.1);
        // Кольцо 0 — `SetupMines(minround=0, maxround=1)`: только `i = 0`.
        setup_mines(
            plan,
            &mut out,
            &mut mask,
            &mut rng,
            &mut roulette,
            (px, py),
            0,
            1,
        );
        // Домашние «каменный лес», 2 камня и 3 леса (`SetupStartingResources`).
        setup_starting_resources(plan, &mut out, &mut mask, &mut rng, &mut roulette, (px, py));
    }

    // Сегмент B: кольца 1..N для ВСЕХ точек, включая никому не доставшиеся
    // (dogenerate.inc:1768-1771). Один поток случайности на весь проход — как
    // у оригинала, где пересев `SetRandomKey` был раньше, на `:1616`.
    let mut rng = Rng::new(plan.seed ^ 0x5249_4E47_5300_0000);
    // `prob*` замеряются ЗДЕСЬ (dogenerate.inc:1715): после каймы, воды и
    // окрестностей стартовых точек, но ДО колец 1..N и рельефа.
    let probs = free_modifiers(&mask, plan.map, &mut rng);
    // Рельеф — восемь групп ПЕРЕД кольцами шахт (dogenerate.inc:1743-1766) и
    // задолго до лесов: место, занятое плато, шахте и лесу уже не достанется.
    setup_relief(plan, &mut out, &mut mask, &mut rng, &mut roulette, probs);
    for point in plan.points.iter() {
        let px = point.x.to_num::<f64>();
        let py = point.y.to_num::<f64>();
        setup_mines(
            plan,
            &mut out,
            &mut mask,
            &mut rng,
            &mut roulette,
            (px, py),
            1,
            0,
        );
    }

    // Сегмент C: леса и камни по всей карте.
    let mut rng = Rng::new(plan.seed.rotate_left(32) ^ 0xA5A5_5A5A_C3C3_3C3C);
    scatter(plan, &mut out, &mut mask, &mut rng, &mut roulette, probs);

    // Сегмент D: зима. Оригинал раскладывает карту ОДИНАКОВО для всех
    // сезонов и лишь в конце обходит объекты окружения, уничтожая лиственные
    // (`dogenerate.inc:1971-1983`). Поэтому проход стоит здесь, ПОСЛЕ всей
    // раскладки: ни маска занятости, ни поток случайности им не тронуты, и
    // зимняя карта на том же сиде отличается от летней ровно на вырубленное.
    out.frozen = sim::season::apply_winter(plan.season, &mut out.nodes, &mut out.decor);

    // Сегмент E: пост-проход `_misc_FixCollisionInertiaObjectsInOnePoint`
    // (`dogenerate.inc:2070` — последнее, что генератор делает с объектами
    // окружения, уже ПОСЛЕ зимней вырубки на `:1971-1983`). Убирает узлы,
    // вставшие в одну точку с точностью 0.001: на них залипает трассировка
    // пути (`misc.script:3743`). Разбор живости всех трёх пост-проходов
    // оригинала — в [`sim::mapfix`].
    out.deduped = sim::mapfix::dedup_objects_in_one_point(&mut out.nodes);
    out
}

/// Четвёрка `probsmall / probmid / problarge / probhuge` —
/// `_misc_GetFreePatternMaskModifier` (misc.script:3931-3941) плюс поправка на
/// размер карты `640/((W+H)/2)` (dogenerate.inc:1718-1725).
///
/// Смысл поправки: `needed = floor(W·H·freq)` растёт как площадь, а частоты
/// падают как сторона, поэтому лесов на карте становится пропорционально
/// СТОРОНЕ, а не площади — крупные карты пустее на единицу площади (§3.9).
fn free_modifiers(mask: &TileMask, map: &Map, rng: &mut Rng) -> [f64; 4] {
    let scale = FREQ_REF_SIDE / ((map.width() as f64 + map.height() as f64) / 2.0);
    let mut out = [0.0; 4];
    for (i, (size, div)) in PROB_SIZES.into_iter().enumerate() {
        out[i] = mask.free_count(size, rng) / div as f64 * scale;
    }
    out
}

/// `SetupMines(pointx, pointy, minround, maxround, minesdensity, spcount)`
/// (dogenerate.inc:522-717): кольца `minround .. rounds-1`, в каждом три вида
/// залежей, на каждый — до 256 попыток встать.
#[allow(clippy::too_many_arguments)]
fn setup_mines(
    plan: &MapPlan,
    out: &mut MapObjects,
    mask: &mut TileMask,
    rng: &mut Rng,
    roulette: &mut Roulette,
    point: (f64, f64),
    minround: usize,
    maxround: usize,
) {
    let table = plan.ring_table();
    let mut rounds = sim::start::mine_rounds(plan.mines_density) as usize;
    if maxround > 0 && rounds > maxround {
        rounds = maxround;
    }
    for i in minround..rounds {
        // Кольца за таблицей у оригинала — `continue` (`4:` в каждой ветке);
        // холостые 256×3 бросков ГПСЧ мы не воспроизводим (решение владельца
        // §26.3: побитовой сверки ГПСЧ нет, сравниваем распределения).
        let Some(&(base, span)) = table.get(i) else {
            continue;
        };
        // Кольцо 2 «Маленькой» карты считается от угла того квадранта, где
        // стоит точка (dogenerate.inc:669-689): у нас начало координат в углу
        // карты, поэтому «pointx <= 0» оригинала — это «левая половина».
        let (cx, cy) = if plan.corner_ring(i) {
            let (w, h) = (plan.map.width() as f64, plan.map.height() as f64);
            let x = if point.0 * 2.0 <= w {
                CORNER_INSET
            } else {
                w - CORNER_INSET
            };
            let y = if point.1 * 2.0 <= h {
                CORNER_INSET
            } else {
                h - CORNER_INSET
            };
            (x, y)
        } else {
            point
        };
        // `if (bDesert) then str := 'desert_'+str` (dogenerate.inc:552-553):
        // ВИД ресурса тот же, меняется только имя группы штампов.
        let groups = if plan.is_desert() {
            &data::patterns::DESERT_MINE_GROUPS
        } else {
            &data::patterns::MINE_GROUPS
        };
        for (j, kind) in MINE_KINDS.into_iter().enumerate() {
            mine_block(
                plan,
                out,
                mask,
                rng,
                roulette,
                (cx, cy),
                groups[j],
                kind,
                base,
                span,
            );
        }
    }
}

/// Рельеф: восемь групп в порядке летней ветки `DoGenerate`
/// (dogenerate.inc:1757-1765).
///
/// ```text
/// plt, mnt, hil := таблица по relieftype           :1624-1650
/// plain := 0.0001/2                                :1727
/// mnt := mnt*problarge; plt := plt*problarge; hil := hil*problarge   :1737-1739
/// pln_huge := plain*probhuge                       :1731
///
/// mountains      mnt        plateau        plt/3
/// plateau_big    plt/3      plateau_small  plt/3
/// plain_huge     pln_huge   hills_dark     hil/2
/// ravine_big     plt/1.5    hills_light    hil/2
/// ```
///
/// Пустынная ветка (`bDesert`, `:1747-1753`) — ПЯТЬ вызовов вместо девяти:
///
/// ```text
/// desert_mountains     mnt        desert_plateau        plt/3
/// desert_plateau_big   plt/3      desert_plateau_small  plt/3
/// desert_plain_big     pln_huge
/// ```
///
/// Летних `ravine_big`, `hills_dark` и `hills_light` в пустыне нет вовсе:
/// переменная `hil` в этой ветке не читается ни разу. Три `desert_plateau*`
/// в поставке битые и приезжают пустыми группами
/// ([`data::patterns::DESERT_RELIEF_GROUPS`]), так что живого рельефа у
/// пустыни остаётся два вызова из пяти — горы и `desert_plain_big`.
///
/// Что несёт каждая группа, замерено по `.pattern` (`terrain-relief.md` §3.5 и
/// сводка `spec-extractor --patterns`): горы — почти нулевое поле высот и
/// 2 106 занятых тайлов (гора это МЕШИ, решение владельца «Рельеф-3»), плато —
/// столовая гора до 4.74 тайла с кольцом обрыва и разрывом-пандусом, овраги —
/// до −3.08 тайла, холмы — до 3.86 тайла и НОЛЬ занятых клеток (по холму
/// ходят).
fn setup_relief(
    plan: &MapPlan,
    out: &mut MapObjects,
    mask: &mut TileMask,
    rng: &mut Rng,
    roulette: &mut Roulette,
    probs: [f64; 4],
) {
    let [_small, _mid, large, huge] = probs;
    let (plt, mnt, hil) = RELIEF_FREQ[(plan.relief_type as usize).min(RELIEF_FREQ.len() - 1)];
    let (plt, mnt, hil) = (plt * large, mnt * large, hil * large);
    let pln_huge = PLAIN * huge;
    let summer: [(&str, f64); 8] = [
        ("mountains", mnt),
        ("plateau_big", plt / 3.0),
        ("plain_huge", pln_huge),
        ("ravine_big", plt / 1.5),
        ("plateau", plt / 3.0),
        ("plateau_small", plt / 3.0),
        ("hills_dark", hil / 2.0),
        ("hills_light", hil / 2.0),
    ];
    let desert: [(&str, f64); 5] = [
        ("desert_mountains", mnt),
        ("desert_plateau_big", plt / 3.0),
        ("desert_plain_big", pln_huge),
        ("desert_plateau", plt / 3.0),
        ("desert_plateau_small", plt / 3.0),
    ];
    let list: &[(&str, f64)] = if plan.is_desert() { &desert } else { &summer };
    for &(group, freq) in list {
        setup_patterns_by_type(plan, out, mask, rng, roulette, group, freq);
    }
}

/// Раскидка групп по всей карте — двадцать вызовов `_misc_SetupPatternsByType`
/// в порядке dogenerate.inc:1838-1906 (`match-map.md` §3.7).
///
/// Порядок важен: каждая успешная постановка занимает место, поэтому группы из
/// конца списка ставятся заведомо хуже. Пропущены только болота, озёра и
/// «тыквы» (`swamp_*`, `lake_*`, `pump`/`christmas`): ресурсных объектов у них
/// в таблице §3.7 нет, а `lake_*` вне пустыни имеет частоту 0 и вызов пуст.
fn scatter(
    plan: &MapPlan,
    out: &mut MapObjects,
    mask: &mut TileMask,
    rng: &mut Rng,
    roulette: &mut Roulette,
    probs: [f64; 4],
) {
    let [small, mid, large, _huge] = probs;
    let mut frs_big = FRS_BIG * small;
    let mut frs_mid = FRS_MID * mid;
    let mut frs_small = FRS_SMALL * large;
    // Пустыня делит все три лесные частоты на 2 — три отдельных `if (bDesert)`
    // подряд (dogenerate.inc:1780-1785), уже ПОСЛЕ умножения на `prob*`
    // (`:1774-1776`).
    if plan.is_desert() {
        frs_big /= 2.0;
        frs_mid /= 2.0;
        frs_small /= 2.0;
    }
    let pln_large = PLAIN * large;
    let pln_mid = PLAIN * 2.0 * mid;
    let pln_small = PLAIN * 6.0 * small;
    // Болота (dogenerate.inc:1732-1734) — те же три формулы, что у полян.
    let swamp_big = PLAIN * large;
    let swamp_medium = PLAIN * 2.0 * mid;
    let swamp_small = PLAIN * 6.0 * small;
    // (группа, частота) в порядке оригинала.
    let plan_list: [(&str, f64); 15] = [
        ("forests_pinefir_big", frs_big / 8.0),
        ("forests_spruce_big", frs_big / 8.0),
        ("forests_pine_big", frs_big / 8.0),
        ("forests_pine_big_2", frs_big / 8.0),
        ("stones", STN1 * small),
        ("plain_big", pln_large),
        ("plain_medium", pln_mid),
        ("forests_spruce_medium", frs_mid / 6.0),
        ("forests_pinefir_medium", frs_mid / 6.0),
        ("forests_pine_medium", frs_mid / 6.0),
        ("stones", STN2 * small),
        ("plain_big", pln_large),
        ("plain_medium", pln_mid),
        ("forests_pinefir_small", frs_small / 4.0),
        ("forests_pine_small", frs_small / 4.0),
    ];
    // Болота (`:1899-1901`) и `plain_small` двадцатым, последним (`:1906`).
    // Между ними `lake_big`/`lake_small` с частотой ровно 0 вне пустыни
    // (`plain*2*0` и `plain*0`, `:1735-1736`) — вызов пустой, `needed = 0`.
    let tail = [
        ("swamp_big", swamp_big),
        ("swamp_medium", swamp_medium),
        ("swamp_small", swamp_small),
        ("plain_small", pln_small),
    ];
    // Пустынная ветка (dogenerate.inc:1803-1832) — ШЕСТНАДЦАТЬ вызовов вместо
    // летних 15+4, свой порядок и свои имена. Болот и `lake_small` в ней нет
    // (они в `else`, `:1899-1906`), зато есть `desert_lake`: `lake_big`
    // присваивается ЗАНОВО на `:1812` уже после блока масштабирования
    // (`:1735-1739`), поэтому на `prob*` не умножается вовсе.
    if plan.is_desert() {
        let lake_big = PLAIN * 35.0;
        let desert: [(&str, f64); 16] = [
            ("desert_forests_big", frs_big / 4.0),
            ("desert_forests_medium", frs_big / 4.0),
            ("desert_stones", STN1 * small),
            ("desert_lake", lake_big),
            ("desert_plain_big", pln_large),
            ("desert_plain_medium", pln_mid),
            ("desert_forests_big", frs_mid / 6.0),
            ("desert_forests_medium", frs_mid / 6.0),
            ("desert_forests_unique", frs_mid / 6.0),
            ("desert_stones", STN2 * small),
            ("desert_plain_big", pln_large),
            ("desert_plain_medium", pln_mid),
            ("desert_forests_small", frs_small / 2.0),
            ("desert_plain_small", pln_small),
            ("desert_forests_big", frs_big / 8.0),
            ("desert_forests_medium", frs_big / 8.0),
        ];
        for (group, freq) in desert {
            setup_patterns_by_type(plan, out, mask, rng, roulette, group, freq);
        }
        return;
    }
    for (group, freq) in plan_list.into_iter().chain(tail) {
        setup_patterns_by_type(plan, out, mask, rng, roulette, group, freq);
    }
}

/// `_misc_SetupPatternsByType(pGenerator, envplHnd, str, freq)`
/// (misc.script:3681-3737):
///
/// ```text
/// mapsizeoptimise := (320*320)/(W*H);  если < 1, то ещё ×0.65
/// trycount := floor(256*mapsizeoptimise)
/// needed   := floor(W*H*freq);  если 0 и freq>0, то needed := round(W*H*freq)
/// for i := 0 .. needed-1:
///    name := GetPatternNameByParser(str)       # рулетка, 1 бросок НА ПАТТЕРН
///    for j := 0 .. trycount-1:
///       x := floor(x0 + RandomExt*W);  y := floor(y0 + RandomExt*H)
///       если CheckStandPatternExt: PatternIncreaseFreq; break
/// ```
///
/// Имя паттерна выбирается ОДИН РАЗ на попытку номер `i`, а не на каждый
/// бросок координат: если конкретный лес никуда не влез за `trycount` бросков,
/// эта единица `needed` пропадает.
fn setup_patterns_by_type(
    plan: &MapPlan,
    out: &mut MapObjects,
    mask: &mut TileMask,
    rng: &mut Rng,
    roulette: &mut Roulette,
    group: &str,
    freq: f64,
) {
    let area = (mask.w as f64) * (mask.h as f64);
    let optimise = {
        let o = TRY_BASE * TRY_BASE / area;
        if o < 1.0 {
            o * TRY_SHRINK
        } else {
            o
        }
    };
    let tries = (TRY_COUNT * optimise).floor().max(1.0) as u32;
    let needed = {
        let n = (area * freq).floor();
        if n == 0.0 && freq > 0.0 {
            (area * freq).round() as u32
        } else {
            n as u32
        }
    };
    for _ in 0..needed {
        let Some(at) = roulette.pick(plan.patterns, group, rng) else {
            return;
        };
        let Some(stamp) = roulette.stamp(plan.patterns, at) else {
            continue;
        };
        for _ in 0..tries {
            let tx = rng.range(mask.w as u64) as i32;
            let ty = rng.range(mask.h as u64) as i32;
            if !stamp_check(mask, stamp, tx, ty, false) {
                continue;
            }
            stamp_check(mask, stamp, tx, ty, true);
            record_stamp(out, plan.patterns, at, tx, ty);
            stamp_objects(out, (mask.w, mask.h), stamp, tx, ty, rng);
            roulette.used(at);
            break;
        }
    }
}

/// `_misc_CheckStandPattern` (misc.script:3384-3512) при `angle = 0` — в
/// генераторе паттерны лесов и камней НИКОГДА не поворачиваются: `angle`
/// участвует только в направлении смещения от точки, а сама постановка идёт
/// через `CheckStandPatternExt(env, name, x, y)`.
///
/// ```text
/// w = (mWidth-1) div 2;   h = (mHeight-1) div 2
/// vMinX = floor(x - w);   vMaxX = vMinX + mWidth - 1
/// vMinY = floor(z - h);   vMaxY = vMinY + mHeight - 1
/// для i := vMinY .. vMaxY-1, j := vMinX .. vMaxX-1
/// ```
///
/// Обрати внимание на `vMaxY-1` / `vMaxX-1`: **последний ряд и последний
/// столбец маски не проверяются и не помечаются** — ошибка оригинала на
/// единицу, из-за которой паттерны могут соприкасаться по одной клетке
/// (`match-map.md` §3.3). Переносится буквально.
///
/// `place = false` — проверка (первый занятый участок клетки валит постановку),
/// `place = true` — пометка. `_misc_CheckStandPatternExt` делает и то и другое,
/// то есть маска обходится ДВАЖДЫ на каждую успешную попытку.
fn stamp_check(mask: &mut TileMask, s: &Stamp, tx: i32, ty: i32, place: bool) -> bool {
    let half_w = (s.width as i32 - 1) / 2;
    let half_h = (s.height as i32 - 1) / 2;
    let min_x = tx - half_w;
    let min_y = ty - half_h;
    let max_x = min_x + s.width as i32 - 1;
    let max_y = min_y + s.height as i32 - 1;
    for i in min_y..max_y {
        for j in min_x..max_x {
            if !s.mask_cell((j - min_x) as u32, (i - min_y) as u32) {
                continue;
            }
            if place {
                mask.mark(j, i);
            } else if !mask.free(j, i) {
                return false;
            }
        }
    }
    true
}

/// Запомнить постановку штампа: рельеф с неё положит [`apply_stamps`].
fn record_stamp(out: &mut MapObjects, db: &PatternDb, at: (usize, usize), tx: i32, ty: i32) {
    let Some(entry) = db.groups.get(at.0).and_then(|g| g.entries.get(at.1)) else {
        return;
    };
    out.stamps.push(StampPlacement {
        stamp: entry.stamp,
        tx,
        ty,
    });
}

/// Объекты штампа в мир: позиция объекта дана в ДРОБНЫХ тайлах от центра
/// штампа (`match-map.md` §3.3), поэтому деревья садятся не по решётке и
/// несколько штук могут попасть в один тайл — именно так лес и выглядит в
/// оригинале.
///
/// Возвращается число РЕСУРСНЫХ объектов: пустой штамп для генератора — это
/// штамп без добычи, декор в счёт не идёт.
///
/// Декор не тратит ни одного броска ГПСЧ — разыгрывать у него нечего, запаса
/// нет. Это не мелочь удобства: пока `wood_hits` бросался бы и на траву,
/// раскладка ВСЕЙ карты поехала бы от одного лишь появления декора в кэше
/// штампов.
fn stamp_objects(
    out: &mut MapObjects,
    bounds: (i32, i32),
    s: &Stamp,
    tx: i32,
    ty: i32,
    rng: &mut Rng,
) -> usize {
    let milli = data::patterns::MILLI_TILE as f64;
    let mut placed = 0;
    for o in &s.objects {
        // Центр тайла постановки — начало отсчёта штампа.
        let x = tx as f64 + 0.5 + o.x as f64 / milli;
        let z = ty as f64 + 0.5 + o.z as f64 / milli;
        // Декор — до всякой случайности и мимо узлов: ни хитов, ни вида
        // ресурса у него нет.
        if o.kind == STAMP_DECOR {
            if x < 0.0 || z < 0.0 || x >= bounds.0 as f64 || z >= bounds.1 as f64 {
                continue;
            }
            out.decor.push(DecorObject {
                matrix: o.matrix,
                art: o.art,
                pos: V2::new(Fx::from_num(x), Fx::from_num(z)),
            });
            continue;
        }
        let hits = if o.kind == STAMP_STONE {
            STONE_HITS
        } else {
            wood_hits(rng)
        };
        let kind = if o.kind == STAMP_STONE {
            RES_STONE
        } else {
            RES_WOOD
        };
        // Объект, вылезший за край карты, отбрасывается: у оригинала мир
        // шире карты на кайму, у нас узел вне `[0, W)` не имеет смысла.
        if x < 0.0 || z < 0.0 || x >= bounds.0 as f64 || z >= bounds.1 as f64 {
            continue;
        }
        out.nodes.push(ResourceNode {
            matrix: o.matrix,
            generation: 0,
            alive: true,
            kind,
            // Порода — из записи штампа: у оригинала это конкретный объект
            // (`pine1`, `spruce1`, `stones3`), а не «дерево вообще».
            art: o.art,
            pos: V2::new(Fx::from_num(x), Fx::from_num(z)),
            hits,
            field: None,
            grid_cell: None,
            stump: false,
        });
        placed += 1;
    }
    placed
}

/// `SetupStartingResources(px, py)` (dogenerate.inc:720-978, `match-map.md`
/// §3.5) — пять блоков вокруг занятой стартовой точки:
///
/// ```text
/// БЛОК 1  «каменный лес»  stoneforests,  dst = 5  + RandomExt*3 + (i+j)*0.5
///         _misc_FillPatternMaskElipse(px, py+2, 12, 15);  mindst := 12
/// БЛОК 2  камень          stones,        dst = 12 + RandomExt*3 + (i+j)*0.5
/// БЛОК 3  ДВА леса        floor(RandomExt*7) из семи групп, dst как у блока 2
///         mindst := 16
/// БЛОК 4  камень          stones,        dst = 16 + RandomExt*2 + (i+j)*0.5
/// БЛОК 5  ОДИН лес        те же семь,    dst = 16 + RandomExt*2 + (i+j)*0.5
///         _misc_FillPatternMaskElipse(px, py+2, 22, 18)
/// ```
///
/// В блоках 4 и 5 случайная добавка `*2`, а не `*3` — не описка спеки.
fn setup_starting_resources(
    plan: &MapPlan,
    out: &mut MapObjects,
    mask: &mut TileMask,
    rng: &mut Rng,
    roulette: &mut Roulette,
    point: (f64, f64),
) {
    let (px, py) = point;
    // Пустыня меняет ТОЛЬКО имена групп (dogenerate.inc:733-741, :772-780,
    // :811-820, :864-867, :894-902): порядок блоков, `mindst`, разброс,
    // расчистки и число попыток — общие с летом.
    let desert = plan.is_desert();
    // Блок 1: `stoneforests` → `desert_forests_big` (`:738`). Группа битая
    // (`generator.cfg:2006-2078`), поэтому у пустынной базы «каменного леса»
    // первого круга НЕ БЫВАЕТ — [`home_block`] вернёт `false`, ГПСЧ не
    // тратится. Ветку `gRecordGeneratorVersion < 77` (`desert_stoneforests`,
    // `:735-736`) не воспроизводим: игра пишет `gDataVersion = 92`
    // (`serial.script:27`), старые реплеи мы не проигрываем.
    let stoneforests = if desert {
        "desert_forests_big"
    } else {
        "stoneforests"
    };
    let stones = if desert { "desert_stones" } else { "stones" };
    let forests: &[&str] = if desert {
        &DESERT_HOME_FOREST_GROUPS
    } else {
        &HOME_FOREST_GROUPS
    };
    home_block(
        plan,
        out,
        mask,
        rng,
        roulette,
        point,
        stoneforests,
        5.0,
        3.0,
    );
    mask.clear_ellipse(px, py + HOME_Z_SHIFT, CLEAR_MID.0, CLEAR_MID.1);
    home_block(plan, out, mask, rng, roulette, point, stones, 12.0, 3.0);
    for _ in 0..2 {
        // Вид леса — бросок ДО поиска места, один на блок (§3.5). В пустыне
        // бросок из ДВУХ имён (`floor(RandomExt*2)`, `:813`), а не из семи.
        let group = forests[rng.range(forests.len() as u64) as usize];
        home_block(plan, out, mask, rng, roulette, point, group, 12.0, 3.0);
    }
    home_block(plan, out, mask, rng, roulette, point, stones, 16.0, 2.0);
    let group = forests[rng.range(forests.len() as u64) as usize];
    home_block(plan, out, mask, rng, roulette, point, group, 16.0, 2.0);
    // Площадка старта (22×18): блокирует дальнюю раскидку у базы (§8.4).
    mask.clear_ellipse(px, py + HOME_Z_SHIFT, CLEAR_OUTER.0, CLEAR_OUTER.1);
}

/// Один блок `SetupStartingResources`: имя паттерна выбирается ОДИН РАЗ на
/// блок, дальше — спираль из 128 итераций по углу, по три шага радиуса на
/// итерацию. Не влез — блок остаётся пустым (§3.5, ключевые свойства).
#[allow(clippy::too_many_arguments)]
fn home_block(
    plan: &MapPlan,
    out: &mut MapObjects,
    mask: &mut TileMask,
    rng: &mut Rng,
    roulette: &mut Roulette,
    point: (f64, f64),
    group: &str,
    mindst: f64,
    span: f64,
) -> bool {
    let Some(at) = roulette.pick(plan.patterns, group, rng) else {
        return false;
    };
    let Some(stamp) = roulette.stamp(plan.patterns, at) else {
        return false;
    };
    for i in 0..HOME_TRIES {
        // Угол фиксируется на итерацию, радиус растёт на 0.5 за каждый шаг.
        let angle = unit(rng) * std::f64::consts::TAU;
        for j in 0..HOME_STEPS {
            let dst = mindst + unit(rng) * span + f64::from(i + j) * HOME_STEP;
            let tx = (point.0 + dst * angle.cos()).round() as i32;
            let ty = (point.1 + dst * angle.sin()).round() as i32;
            if !stamp_check(mask, stamp, tx, ty, false) {
                continue;
            }
            stamp_check(mask, stamp, tx, ty, true);
            record_stamp(out, plan.patterns, at, tx, ty);
            stamp_objects(out, (mask.w, mask.h), stamp, tx, ty, rng);
            roulette.used(at);
            return true;
        }
    }
    false
}

/// Одна залежь: рулетка выбирает ШТАМП, и он ставится целиком
/// (`dogenerate.inc:556-707`, тело `for k:=0 to trycount-1`).
///
/// Порядок бросков внутри попытки — оригинала:
///
/// 1. `_misc_GetPatternNameByParser(name, pPatternList)` (`:557`) — рулетка по
///    `Freq`; успех гасит частоту впятеро (`_misc_PatternIncreaseFreq`, `:706`);
/// 2. `dst` — `case i of` по кольцу и размеру карты (`:560-655`), у нас это
///    таблица `plan.ring_table()`;
/// 3. `angle := RandomExt*360` (`:695`).
///
/// Дальше `_misc_CheckStandPatternExt` (`misc.script:3516-3521`) — ДВА вызова
/// `_misc_CheckStandPattern`: первый проверяет, второй ставит. Это и есть
/// разница с прежней постановкой: залежь занимает МАСКУ ШТАМПА 8×10, а не
/// диск радиуса 2 ([`NODE_CLEAR`]), поэтому лес и камни к воронке вплотную
/// больше не подходят (баг владельца 16 — «вокруг шахт нет ёлок»).
///
/// Поставленный штамп запоминается в узле ([`data::patterns::MINE_STAMPS`]):
/// клиент рисует ИМЕННО ЕГО состав, а не гадает по координатам — какой из
/// пяти выпал, знает только генератор.
///
/// Без каталога залежей (синтетические штампы на машине без Steam-копии)
/// остаётся прежний путь: одна нода с диском занятости.
#[allow(clippy::too_many_arguments)]
fn mine_block(
    plan: &MapPlan,
    out: &mut MapObjects,
    mask: &mut TileMask,
    rng: &mut Rng,
    roulette: &mut Roulette,
    point: (f64, f64),
    group: &str,
    kind: u8,
    base: f64,
    span: f64,
) -> bool {
    let (cx, cy) = point;
    if plan.patterns.group(group).is_none() {
        // Залежь не истощается — `hits = 1`, чтобы прямой сборкой в реплее
        // ноду не занулило (`match-map.md` §7.4).
        return place_node(
            &mut out.nodes,
            mask,
            rng,
            cx,
            cy,
            base,
            span,
            kind,
            1,
            MINE_TRIES,
        );
    }
    for _ in 0..MINE_TRIES {
        let Some(at) = roulette.pick(plan.patterns, group, rng) else {
            return false;
        };
        let Some(stamp) = roulette.stamp(plan.patterns, at) else {
            return false;
        };
        let dst = base + span * unit(rng);
        let angle = unit(rng) * std::f64::consts::TAU;
        let tx = (cx + dst * angle.cos()).round() as i32;
        let ty = (cy + dst * angle.sin()).round() as i32;
        if !stamp_check(mask, stamp, tx, ty, false) {
            continue;
        }
        stamp_check(mask, stamp, tx, ty, true);
        record_stamp(out, plan.patterns, at, tx, ty);
        let art = data::patterns::mine_stamp_index(&stamp.name);
        push_node(&mut out.nodes, kind, tx, ty, 1, art);
        // Ресурсные объекты штампа — настоящие узлы, а не декор: ёлочки
        // `firsmall1` у `mnc_4`, `mni_2`, `mni_5` и `mng_3` проходят
        // классификацию `initial.inc:57` как ДЕРЕВО, значит в оригинале это
        // рубимые `TRes`. Клиент их из состава штампа выкидывает — иначе
        // нарисует дважды.
        stamp_objects(out, (mask.w, mask.h), stamp, tx, ty, rng);
        roulette.used(at);
        return true;
    }
    false
}

/// Замена `RandomExt` оригинала: равномерное на `[0, 1)` с шагом 1e-6.
fn unit(rng: &mut Rng) -> f64 {
    rng.range(1_000_000) as f64 / 1_000_000.0
}

/// Поставить одиночный узел на «спирали» вокруг `(px, py)`: угол случайный,
/// дистанция `base + span·r`. Пропускается вне карты или на занятой клетке.
#[allow(clippy::too_many_arguments)]
fn place_node(
    nodes: &mut Vec<ResourceNode>,
    mask: &mut TileMask,
    rng: &mut Rng,
    px: f64,
    py: f64,
    base: f64,
    span: f64,
    kind: u8,
    hits: i64,
    tries: u32,
) -> bool {
    for _ in 0..tries {
        let r = rng.range(1000) as f64 / 1000.0;
        let a = rng.range(3600) as f64 / 3600.0 * std::f64::consts::TAU;
        let dist = base + span * r;
        let tx = (px + dist * a.cos()).round() as i32;
        let ty = (py + dist * a.sin()).round() as i32;
        if !mask.free(tx, ty) {
            continue;
        }
        push_node(nodes, kind, tx, ty, hits, 0);
        mask.mark_disc(tx, ty, NODE_CLEAR);
        return true;
    }
    false
}

/// Сборка ноды в мировой позиции центра тайла. `art` — порода
/// ([`data::patterns::ENV_ART`]) у дерева и камня либо поставленный штамп
/// ([`data::patterns::MINE_STAMPS`]) у залежи; `0` — «неизвестно», клиент
/// возьмёт фолбэк.
fn push_node(nodes: &mut Vec<ResourceNode>, kind: u8, tx: i32, ty: i32, hits: i64, art: u16) {
    nodes.push(ResourceNode {
        matrix: None,
        generation: 0,
        alive: true,
        kind,
        art,
        pos: Map::tile_center(tx, ty),
        hits,
        field: None,
        // Ячейку решётки окружения проставит `World::adopt_nodes`.
        grid_cell: None,
        stump: false,
    });
}

/// Запас дерева — ветка `env/env.inc/initial.inc:79-89` (`match-map.md` §4,
/// `explosions-and-env.md` §4 и §8 п. 5). Бросков ДВА, и они независимы:
/// `rnd` (`:79`) выбирает ветку, величину даёт СВЕЖИЙ `random` в теле ветки:
///
/// * `rnd>0.8` → `floor(8000·(1+r₂))` — 8000…16000, 20 % деревьев (`:80-81`);
/// * `rnd>0.65` → `floor(125·(1+4·r₂))` — 125…625, 15 % (`:83-84`);
/// * `rnd<0.2` → `10` — ровно 10 и БЕЗ второго броска (`:86-87`);
/// * иначе → `floor(10 + rnd·(0.5+r₂·0.5)·100)` — 20…75, 45 % (`:89`).
///
/// Подстановка `rnd` вместо `r₂` (как было до N-K99) сжимает «толстые»
/// деревья к верхнему краю: ветка A давала бы 14400…16000 вместо
/// 8000…16000, ветка B — 331…625 вместо 125…625, ветка D — 20…75, но с
/// корреляцией порога и величины. Ветка «10» поток случайности не трогает —
/// второй бросок берётся только там, где он есть в оригинале.
///
/// Оригинал бросает `random` (игровой поток), у нас поток один —
/// расхождение безобидное (§6 п.8).
fn wood_hits(rng: &mut Rng) -> i64 {
    let rnd = unit(rng);
    if rnd > 0.8 {
        (8000.0 * (1.0 + unit(rng))).floor() as i64
    } else if rnd > 0.65 {
        (125.0 * (1.0 + unit(rng) * 4.0)).floor() as i64
    } else if rnd < 0.2 {
        10
    } else {
        (10.0 + rnd * (0.5 + unit(rng) * 0.5) * 100.0).floor() as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::map::HeightMask;

    fn points() -> Vec<V2> {
        vec![V2::from_int(48, 48), V2::from_int(120, 120)]
    }

    /// Только узлы генератора: декор проверяют отдельные тесты, а этим
    /// пятнадцати он не нужен.
    fn generate_nodes(plan: &MapPlan) -> Vec<ResourceNode> {
        generate_objects(plan).nodes
    }

    /// Каталог штампов тестов — СИНТЕТИКА: она не зависит от Steam-копии,
    /// поэтому гейт зелен на любой машине. Настоящие штампы из `pattern.lib`
    /// проверяет отдельный тест [`real_stamps_match_the_scout_measurements`],
    /// который без кэша просто пропускается.
    fn db() -> PatternDb {
        crate::stamps::synthetic()
    }

    /// План с картой 192×192 без воды и обеими точками занятыми.
    fn plan<'a>(
        map: &'a Map,
        pts: &'a [V2],
        occ: &'a [bool],
        seed: u64,
        patterns: &'a PatternDb,
    ) -> MapPlan<'a> {
        MapPlan {
            seed,
            map,
            points: pts,
            occupied: occ,
            mines_density: 1,
            season: sim::start::SEASON_SUMMER,
            relief_type: 3,
            patterns,
        }
    }

    fn dist(n: &ResourceNode, cx: f64, cy: f64) -> f64 {
        let dx = n.pos.x.to_num::<f64>() - cx;
        let dy = n.pos.y.to_num::<f64>() - cy;
        (dx * dx + dy * dy).sqrt()
    }

    /// Один сид — один и тот же набор узлов бит-в-бит (карта едет данными, §8.8).
    #[test]
    fn deterministic_by_seed() {
        let map = Map::open(192, 192);
        let pts = points();
        let occ = [true, true];
        let pats = db();
        let a = generate_nodes(&plan(&map, &pts, &occ, 7, &pats));
        let b = generate_nodes(&plan(&map, &pts, &occ, 7, &pats));
        assert_eq!(a, b, "двойной прогон одного сида — одна карта");
        let c = generate_nodes(&plan(&map, &pts, &occ, 8, &pats));
        assert_ne!(a, c, "другой сид — другая карта");
    }

    /// Вокруг каждой точки — по одной залежи золота/железа/угля НА КОЛЬЦО.
    /// При «Средне» (1) колец четыре, значит по 4 залежи каждого вида на
    /// точку (`mapgen-resources.md` §3.8).
    #[test]
    fn each_point_gets_four_rings_at_medium_density() {
        let map = Map::open(320, 320);
        let pts = points();
        let occ = [true, true];
        let pats = db();
        let nodes = generate_nodes(&plan(&map, &pts, &occ, 3, &pats));
        for kind in [RES_GOLD, RES_IRON, RES_COAL] {
            assert_eq!(
                nodes.iter().filter(|n| n.kind == kind).count(),
                8,
                "4 кольца × 2 точки залежей вида {kind}"
            );
        }
    }

    /// **Кольца без дыры** (`improvements.ron` `mapgen-no-ring-hole`): на
    /// карте 320 при ≤ 4 точках «Мало» даёт ТРИ кольца, а не два.
    ///
    /// Замер по расстояниям: у оригинала кольца 0 и 1 лежат в `[14,22]` и
    /// `[32,42]`, а второго нет вовсе. У нас третье кольцо стоит в `[70,82]`
    /// — по полной таблице, той же, что на карте 256.
    #[test]
    fn three_mine_rings_on_320_with_few_points() {
        let map = Map::open(320, 320);
        let pts = vec![V2::from_int(160, 160)];
        let occ = [true];
        let pats = db();
        let nodes = generate_nodes(&MapPlan {
            seed: 4,
            map: &map,
            points: &pts,
            occupied: &occ,
            mines_density: 0, // «Мало» — три кольца
            season: sim::start::SEASON_SUMMER,
            relief_type: 3,
            patterns: &pats,
        });
        let deposits: Vec<f64> = nodes
            .iter()
            .filter(|n| n.is_deposit())
            .map(|n| dist(n, 160.0, 160.0))
            .collect();
        assert_eq!(deposits.len(), 9, "три кольца × три вида залежей");
        let ring = |lo: f64, hi: f64| deposits.iter().filter(|d| (lo..=hi).contains(*d)).count();
        assert_eq!(ring(13.0, 23.0), 3, "кольцо 0: 14+8r");
        assert_eq!(ring(31.0, 43.0), 3, "кольцо 1: 32+10r");
        assert_eq!(
            ring(69.0, 83.0),
            3,
            "кольцо 2: 70+12r — то самое, которого у оригинала нет"
        );
    }

    /// «Ресурсы» задают число колец: 0 → 3, 1 → 4, 2 → 4 (пятое кольцо у
    /// оригинала `continue` в каждой ветке, `mapgen-resources.md` §3.8).
    #[test]
    fn density_sets_the_number_of_rings() {
        let map = Map::open(320, 320);
        let pts = vec![V2::from_int(160, 160)];
        let occ = [true];
        let pats = db();
        let count = |density: u8| {
            generate_nodes(&MapPlan {
                seed: 11,
                map: &map,
                points: &pts,
                occupied: &occ,
                mines_density: density,
                season: sim::start::SEASON_SUMMER,
                relief_type: 3,
                patterns: &pats,
            })
            .iter()
            .filter(|n| n.is_deposit())
            .count()
        };
        assert_eq!((count(0), count(1), count(2)), (9, 12, 12));
    }

    /// Незанятая точка получает кольца 1..N, но НЕ кольцо 0 и НЕ домашние
    /// лес с камнем (dogenerate.inc:982, 1769-1770).
    #[test]
    fn empty_point_gets_outer_rings_only() {
        let map = Map::open(320, 320);
        let pts = vec![V2::from_int(80, 80), V2::from_int(240, 240)];
        let pats = db();
        let nodes = generate_nodes(&MapPlan {
            seed: 19,
            map: &map,
            points: &pts,
            occupied: &[true, false],
            mines_density: 0,
            season: sim::start::SEASON_SUMMER,
            relief_type: 3,
            patterns: &pats,
        });
        let near = |cx: f64, cy: f64, lo: f64, hi: f64, dep: bool| {
            nodes
                .iter()
                .filter(|n| n.is_deposit() == dep)
                .filter(|n| (lo..=hi).contains(&dist(n, cx, cy)))
                .count()
        };
        assert_eq!(near(80.0, 80.0, 13.0, 23.0, true), 3, "занятая: кольцо 0");
        assert_eq!(
            near(240.0, 240.0, 13.0, 23.0, true),
            0,
            "пустая точка кольца 0 не получает"
        );
        assert_eq!(
            near(240.0, 240.0, 31.0, 43.0, true),
            3,
            "но кольцо 1 у неё есть"
        );
    }

    /// **Тег 110 занимает тайл** (вердикт судьи П8, п. 1). Полуклетка
    /// получает 110 только там, где до этого была ВОДА (тег 87), а у
    /// оригинала любая водная полуклетка делает тайл занятым
    /// (texturemap.inc:188-196, до полосы берега). Правило высоты не
    /// подстрахует: вода красится квадрантом «влево-вверх», то есть одна
    /// мокрая вершина занимает четыре тайла, а высоту мы читаем по одной
    /// вершине на тайл.
    ///
    /// Тайл `(5,10)` той же карты, что в `map.rs::lake_mask_gives_water_...`
    /// (озеро 12×12 на карте 24×24): его левая-верхняя вершина суха, а
    /// полуклетка `(11,20)` несёт 110.
    /// Карта из речных полос — геометрия замера судьи: ширина 6 тайлов,
    /// период 16, сторона `side`. `vertical` разворачивает полосы поперёк:
    /// ориентация берега наблюдаема (см. `water_border_tile_is_occupied`).
    fn river_stripes(side: u32, vertical: bool) -> Map {
        let s = side as usize;
        let mut blue = vec![0u8; s * s];
        for (y, row) in blue.chunks_mut(s).enumerate() {
            for (x, px) in row.iter_mut().enumerate() {
                let along = if vertical { x } else { y };
                if along % 16 < 6 {
                    *px = 255;
                }
            }
        }
        let mut map = Map::open(side, side);
        map.generate_terrain(&HeightMask::new(side, side, blue));
        map
    }

    /// Эталон занятости — НЕЗАВИСИМАЯ транскрипция правила оригинала, а не
    /// копия [`TileMask::from_map`].
    ///
    /// Оригинал собирает `gPatternMask` ДО того, как покрашена полоса берега
    /// (texturemap.inc:188-196 внутри `GenerateMap`, а
    /// `_misc_SetShoresCollision` — только на dogenerate.inc:2068), поэтому
    /// эталон сначала ОТКАТЫВАЕТ покраску (`110 → 87`, `109 → 0` — обратное
    /// правило `Map::set_shores_collision`), а потом применяет исходный
    /// критерий скрипта: `if GetMapCollisionTag(...) <> 0 then
    /// gPatternMask[x div 2, y div 2] := True` — ЛЮБОЙ ненулевой тег любой из
    /// четырёх полуклеток занимает тайл. Сверху — берег по высоте
    /// (dogenerate.inc:1574-1578) и кайма `r = 3` (`:1613`).
    ///
    /// Разница с нашей реализацией именно в этом: она не откатывает теги, а
    /// перечисляет свободные (`TAG_NONE | TAG_LANDBORDER`). Совпадение двух
    /// путей и есть предмет сверки.
    fn occupied_like_original(map: &Map) -> TileMask {
        /// Тег, который был на полуклетке ДО `_misc_SetShoresCollision`.
        fn before_shores(tag: u8) -> u8 {
            match tag {
                sim::map::TAG_WATERBORDER => sim::map::TAG_WATER,
                TAG_LANDBORDER => TAG_NONE,
                t => t,
            }
        }
        let (w, h) = (map.width() as i32, map.height() as i32);
        let mut mask = TileMask::new(w, h);
        for hz in 0..h * 2 {
            for hx in 0..w * 2 {
                if before_shores(map.tag(hx, hz, Layer::Units)) != TAG_NONE {
                    mask.mark(hx / 2, hz / 2);
                }
            }
        }
        for ty in 0..h {
            for tx in 0..w {
                if map.height_at_vertex(tx, ty) < water_shore_height() {
                    mask.mark(tx, ty);
                }
            }
        }
        mask.border(BORDER_LO, BORDER_HI);
        mask
    }

    /// Занятость по ПРЕЖНЕМУ, ошибочному правилу — «110 тоже свободна».
    /// Нужна, чтобы тест доказывал, что ловит починенный дефект.
    fn occupied_old_way(map: &Map) -> TileMask {
        let (w, h) = (map.width() as i32, map.height() as i32);
        let mut mask = TileMask::new(w, h);
        for ty in 0..h {
            for tx in 0..w {
                let blocked = (0..2).any(|dz| {
                    (0..2).any(|dx| {
                        !matches!(
                            map.tag(tx * 2 + dx, ty * 2 + dz, Layer::Units),
                            TAG_NONE | TAG_LANDBORDER | sim::map::TAG_WATERBORDER
                        )
                    })
                });
                if blocked || map.height_at_vertex(tx, ty) < water_shore_height() {
                    mask.mark(tx, ty);
                }
            }
        }
        mask.border(BORDER_LO, BORDER_HI);
        mask
    }

    fn count_occupied(m: &TileMask) -> usize {
        m.occ.iter().filter(|o| **o).count()
    }

    /// **Тайл с полуклеткой 110 занят** — и утечка прежнего правила зависит
    /// от ОРИЕНТАЦИИ берега.
    ///
    /// Замер судьи П8, второй круг, те же полосы шириной 6 с периодом 16 на
    /// 128×128, занятых тайлов «старое правило / правило оригинала»:
    ///
    /// | геометрия | сглаживание | старое | оригинал | разница |
    /// |---|---|---:|---:|---:|
    /// | полосы вертикальные | да | 5152 | 5971 | **819** |
    /// | полосы горизонтальные | да | 5957 | 5978 | **21** |
    /// | любые | нет | 9496 | 9496 | **0** |
    ///
    /// Источник анизотропии — порядок обхода в `Map::set_shores_collision`:
    /// внешний цикл по X, покраска ПО МЕСТУ (`for i := 0 to 2*w-1 do for
    /// j := 0 to 2*h-1`, misc.script:5170-5171). От того, вдоль какой оси
    /// идёт берег, зависит, какие водные полуклетки успеют стать 110 раньше,
    /// чем соседняя суша станет 109. Это буквальная транскрипция оригинала,
    /// а не наша ошибка.
    ///
    /// Без прибрежного сглаживания утечки нет вовсе: без градиента высот
    /// правило берега `h < -0.1` накрывает всю полосу целиком. То есть
    /// сглаживание утечку СОЗДАЁТ — оно поднимает мелководье выше `-0.1`, и
    /// тег 110 остаётся единственным свидетелем того, что там была вода.
    #[test]
    fn water_border_tile_is_occupied() {
        for vertical in [false, true] {
            let map = river_stripes(128, vertical);
            let mask = TileMask::from_map(&map);
            let want = occupied_like_original(&map);
            let old = occupied_old_way(&map);

            // Тайл, на котором развилка наблюдаема: полуклетка с тегом 110
            // есть, а левая-верхняя вершина СУХА (>= -0.1), то есть правило
            // берега по высоте про него молчит.
            // Ищем В СЕРЕДИНЕ карты (кайма r=3 занимает всё подряд у любого
            // правила) и требуем, чтобы других причин занять тайл не было.
            let bad = (BORDER_LO..128 - BORDER_HI)
                .flat_map(|ty| (BORDER_LO..128 - BORDER_HI).map(move |tx| (tx, ty)))
                .find(|(tx, ty)| {
                    map.height_at_vertex(*tx, *ty) >= water_shore_height()
                        && (0..2).all(|dz| {
                            (0..2).all(|dx| {
                                matches!(
                                    map.tag(tx * 2 + dx, ty * 2 + dz, Layer::Units),
                                    TAG_NONE | TAG_LANDBORDER | sim::map::TAG_WATERBORDER
                                )
                            })
                        })
                        && (0..2).any(|dz| {
                            (0..2).any(|dx| {
                                map.tag(tx * 2 + dx, ty * 2 + dz, Layer::Units)
                                    == sim::map::TAG_WATERBORDER
                            })
                        })
                })
                .expect("на речной геометрии такой тайл обязан найтись");
            assert!(
                !mask.free(bad.0, bad.1),
                "vertical={vertical}: тайл {bad:?} несёт полуклетку 110 \
                 (бывшая вода) — обязан быть занят"
            );
            assert!(
                old.free(bad.0, bad.1),
                "vertical={vertical}: тайл {bad:?} обязан ловить ИМЕННО \
                 прежнее правило, иначе сверка ниже ничего не значит"
            );

            // Поклеточно против независимой транскрипции правила оригинала.
            assert_eq!(
                mask.occ, want.occ,
                "vertical={vertical}: занятость обязана совпадать с правилом \
                 оригинала поклеточно"
            );
            assert!(
                count_occupied(&old) < count_occupied(&want),
                "vertical={vertical}: прежнее правило обязано недосчитывать"
            );

            // Сухая земля под тегом 109 свободна — иначе мы бы просто заняли
            // всё подряд и тест был бы беззубым.
            let land = (BORDER_LO..128 - BORDER_HI)
                .flat_map(|ty| (BORDER_LO..128 - BORDER_HI).map(move |tx| (tx, ty)))
                .find(|(tx, ty)| {
                    map.height_at_vertex(*tx, *ty) >= water_shore_height()
                        && (0..2).all(|dz| {
                            (0..2).all(|dx| {
                                matches!(
                                    map.tag(tx * 2 + dx, ty * 2 + dz, Layer::Units),
                                    TAG_NONE | TAG_LANDBORDER
                                )
                            })
                        })
                        && (0..2).any(|dz| {
                            (0..2).any(|dx| {
                                map.tag(tx * 2 + dx, ty * 2 + dz, Layer::Units) == TAG_LANDBORDER
                            })
                        })
                })
                .expect("сухой тайл с тегом 109 на этой карте есть");
            assert!(
                mask.free(land.0, land.1),
                "vertical={vertical}: тайл {land:?} — чистая суша под 109, \
                 обязан остаться свободным"
            );
        }
    }

    /// Утечка прежнего правила АНИЗОТРОПНА, и вертикальный берег теряет на
    /// два порядка больше горизонтального. Тест держит именно это число,
    /// потому что первая редакция разбора объясняла разрыв сглаживанием — и
    /// была неправа (см. таблицу у `water_border_tile_is_occupied`).
    #[test]
    fn old_rule_leak_depends_on_shore_orientation() {
        let leak = |m: &Map| {
            count_occupied(&occupied_like_original(m)) - count_occupied(&occupied_old_way(m))
        };
        let horizontal = leak(&river_stripes(128, false));
        let vertical = leak(&river_stripes(128, true));
        assert_eq!(
            (horizontal, vertical),
            (21, 819),
            "замер судьи П8: горизонтальные полосы теряли 21 тайл, \
             вертикальные — 819"
        );

        // И вторая половина того же вывода: утечку СОЗДАЁТ прибрежное
        // сглаживание. Без него мелководье остаётся ниже -0.1, правило
        // берега накрывает полосу целиком, и обоим правилам всё равно, что
        // там за тег.
        for vertical in [false, true] {
            let mut map = Map::open(128, 128);
            let mut blue = vec![0u8; 128 * 128];
            for (y, row) in blue.chunks_mut(128).enumerate() {
                for (x, px) in row.iter_mut().enumerate() {
                    if (if vertical { x } else { y }) % 16 < 6 {
                        *px = 255;
                    }
                }
            }
            let mask = HeightMask::new(128, 128, blue);
            // Тот же конвейер, что `Map::generate_terrain`, БЕЗ шага
            // `smooth_heights_near_water`.
            map.apply_mask_heights(&mask);
            map.build_water_fields(&mask);
            map.apply_mask_collision(&mask);
            map.fill_pockets();
            map.set_shores_collision();
            assert_eq!(
                leak(&map),
                0,
                "vertical={vertical}: без сглаживания утечки нет вовсе"
            );
        }
    }

    /// **Размер карты проверяется ПЕРВЫМ** (вердикт судьи П8, п. 2):
    /// `if (mapsize>2) then // tiny` (dogenerate.inc:571), и только в его
    /// `else` — `if (spcount<=4)` (`:604`). Шесть точек на карте 256 берут
    /// [`RINGS_FEW`] (`32+10r`, `70+12r`), а не [`RINGS_MANY`] (`23+10r`,
    /// `39+9r`).
    #[test]
    fn tiny_map_keeps_the_few_points_table_with_many_points() {
        let map = Map::open(256, 256);
        let pts: Vec<V2> = (0..6).map(|i| V2::from_int(40 + i * 30, 128)).collect();
        let occ = vec![false; pts.len()];
        let pats = db();
        let plan = MapPlan {
            seed: 23,
            map: &map,
            points: &pts,
            occupied: &occ,
            mines_density: 1,
            season: sim::start::SEASON_SUMMER,
            relief_type: 3,
            patterns: &pats,
        };
        assert_eq!(plan.ring_table(), &RINGS_FEW);
        assert!(
            !plan.corner_ring(CORNER_RING),
            "угловой отсчёт кольца 2 требует ещё и spcount<=4 (:658)"
        );
        // А та же шестёрка на карте 320 берёт широкую таблицу.
        let big = Map::open(320, 320);
        let plan320 = MapPlan { map: &big, ..plan };
        assert_eq!(plan320.ring_table(), &RINGS_MANY);
    }

    /// Вода — арбитр расстановки: на карте, где всё мокрое, не встаёт ни один
    /// узел (`mapgen-resources.md` §3.6).
    #[test]
    fn nothing_stands_in_water() {
        let mut map = Map::open(64, 64);
        map.generate_terrain(&HeightMask::new(64, 64, vec![255; 64 * 64]));
        let pts = vec![V2::from_int(32, 32)];
        let pats = db();
        let nodes = generate_nodes(&plan(&map, &pts, &[true], 5, &pats));
        assert!(nodes.is_empty(), "в воду поставлено {} узлов", nodes.len());
    }

    /// У каждой базы рядом есть и дерево, и камень (домашний набор, §8.3).
    #[test]
    fn each_base_has_home_wood_and_stone() {
        let map = Map::open(192, 192);
        let pts = points();
        let occ = [true, true];
        let pats = db();
        let nodes = generate_nodes(&plan(&map, &pts, &occ, 11, &pats));
        for p in &pts {
            let (px, py) = (p.x.to_num::<f64>(), p.y.to_num::<f64>());
            assert!(
                nodes
                    .iter()
                    .any(|n| n.kind == RES_WOOD && dist(n, px, py) < 25.0),
                "у базы должно быть дерево в радиусе 25 тайлов"
            );
            assert!(
                nodes
                    .iter()
                    .any(|n| n.kind == RES_STONE && dist(n, px, py) < 25.0),
                "у базы должен быть камень"
            );
        }
    }

    /// Леса и камни раскиданы ПО ВСЕЙ карте, а не только у баз: есть узлы обоих
    /// видов дальше 30 тайлов от любой стартовой точки (§3.7).
    #[test]
    fn scatter_spreads_forests_and_stones_over_the_whole_map() {
        let map = Map::open(256, 256);
        let pts = points();
        let occ = [true, true];
        let pats = db();
        let nodes = generate_nodes(&plan(&map, &pts, &occ, 21, &pats));
        let far = |n: &ResourceNode| {
            pts.iter()
                .all(|p| dist(n, p.x.to_num::<f64>(), p.y.to_num::<f64>()) > 30.0)
        };
        assert!(
            nodes.iter().any(|n| n.kind == RES_WOOD && far(n)),
            "дальние леса есть"
        );
        assert!(
            nodes.iter().any(|n| n.kind == RES_STONE && far(n)),
            "дальние камни есть"
        );
        // Раскидка масштабируется с площадью — на большой карте узлов много.
        assert!(
            nodes.iter().filter(|n| n.kind == RES_WOOD).count() > 100,
            "лесов на 256×256 должно быть заметно больше домашних"
        );
    }

    /// Узлы не вылезают за карту, а КАЙМА `r = 3` держит ШТАМП, а не его
    /// объекты.
    ///
    /// Это свойство оригинала, а не наша поблажка: `gPatternMask` проверяется
    /// только для клеток маски паттерна (misc.script:3492-3510), а объекты
    /// внутри штампа лежат где нарисовал художник и никакой проверки не
    /// проходят вовсе. Поэтому дерево с краю штампа спокойно оказывается на
    /// каёмке. Наше единственное дополнение — отбрасывание объектов, вылезших
    /// ЗА карту ([`stamp_objects`]): узел вне `[0, W)` не имеет смысла.
    #[test]
    fn nothing_leaves_the_map() {
        let map = Map::open(192, 192);
        let pts = points();
        let occ = [true, true];
        let pats = db();
        let nodes = generate_nodes(&plan(&map, &pts, &occ, 13, &pats));
        let (w, h) = (192.0, 192.0);
        for n in &nodes {
            let (x, y) = (n.pos.x.to_num::<f64>(), n.pos.y.to_num::<f64>());
            assert!(
                x >= 0.0 && y >= 0.0 && x < w && y < h,
                "узел вне карты: {x},{y}"
            );
        }
    }

    /// **Пост-проходы генератора (N-K21) на живой карте: оба свойства сразу.**
    ///
    /// 1. Двух узлов в одной точке с точностью `epsilon = 0.001`
    ///    (`misc.script:3749`) на выходе [`generate_objects`] нет — это
    ///    `_misc_FixCollisionInertiaObjectsInOnePoint` (`:3741-3780`,
    ///    вызов `dogenerate.inc:2070`).
    /// 2. Ни один объект окружения — ни узел, ни декор — не лежит вне
    ///    прямоугольника карты. Это НЕ порт
    ///    `_misc_RemoveEnvObjectsOutsideOfMap`: её единственный вызов
    ///    (`serial.script:489`) стоит под `gSerialVersion=73`, то есть чинит
    ///    старый сейв, а не генерацию. У нас свойство держит постановка
    ///    ([`stamp_objects`]), проход-уборщик не нужен — тест сторожит именно
    ///    это.
    ///
    /// Перебор по нескольким сидам: одна раскладка ничего не доказывает.
    #[test]
    fn post_passes_leave_no_twins_and_nothing_outside() {
        let map = Map::open(192, 192);
        let pts = points();
        let occ = [true, true];
        let pats = db();
        let (w, h) = (192.0, 192.0);
        for seed in [1u64, 7, 13, 42, 100] {
            let out = generate_objects(&plan(&map, &pts, &occ, seed, &pats));
            assert_eq!(out.deduped, 0, "сид {seed}: дедупликация что-то нашла — проверь, не появился ли источник совпадающих позиций");
            // Независимая проверка свойства: порядок по x, сравнение внутри
            // полосы шириной eps (двойной цикл по тысячам узлов в debug
            // считался бы минутами).
            let mut by_x: Vec<V2> = out.nodes.iter().map(|n| n.pos).collect();
            by_x.sort_by_key(|p| p.x.to_bits());
            for (i, a) in by_x.iter().enumerate() {
                for b in &by_x[i + 1..] {
                    if b.x - a.x >= sim::mapfix::ONE_POINT_EPS {
                        break;
                    }
                    assert!(
                        !sim::mapfix::in_one_point(*a, *b),
                        "сид {seed}: два узла в одной точке {a:?}"
                    );
                }
            }
            for (x, y) in out
                .nodes
                .iter()
                .map(|n| n.pos)
                .chain(out.decor.iter().map(|d| d.pos))
                .map(|p| (p.x.to_num::<f64>(), p.y.to_num::<f64>()))
            {
                assert!(
                    x >= 0.0 && y >= 0.0 && x < w && y < h,
                    "сид {seed}: объект окружения вне карты: {x},{y}"
                );
            }
        }
    }

    /// **Кайма и площадка старта держат ШТАМП — проверка свойством, а не
    /// порогом.**
    ///
    /// Прежние редакции этих двух тестов мерили расстояние от стартовой точки
    /// до ближайшего узла («не ближе 5 тайлов», потом «не ближе 4») и пустоту
    /// первого тайла каймы. Обе величины ЕЗДЯТ ОТ СИДА и от раскладки
    /// художника: объекты внутри штампа не проверяются по `gPatternMask`
    /// вовсе (misc.script:3492-3510 смотрит только на клетки маски), поэтому
    /// насколько свесится крайнее дерево — вопрос того, какой именно штамп
    /// выпал и под каким радиусом встал. Подгонять порог под сид — это
    /// закреплять случайность.
    ///
    /// Проверяемо точно другое, и это ровно то правило, которое несёт
    /// оригинал: **штамп встаёт тогда и только тогда, когда ни одна
    /// УЧАСТВУЮЩАЯ клетка его маски не попала в занятое** — в кайму `3/2`,
    /// в эллипс площадки 5×7, в воду или в чужой паттерн.
    ///
    /// Перебор исчерпывающий: все центры карты 40×40 против независимой
    /// транскрипции геометрии `_misc_CheckStandPattern` (тот же приём, что у
    /// [`occupied_like_original`]).
    #[test]
    fn stamp_stands_iff_no_participating_cell_is_occupied() {
        /// Независимая транскрипция: какие клетки карты проверяет штамп с
        /// центром `(tx, ty)`. Формула — `match-map.md` §3.3, включая
        /// пропуск последних строки и столбца (`vMaxY-1` / `vMaxX-1`).
        fn cells(s: &Stamp, tx: i32, ty: i32) -> Vec<(i32, i32)> {
            let (w, h) = (s.width as i32, s.height as i32);
            let (min_x, min_y) = (tx - (w - 1) / 2, ty - (h - 1) / 2);
            let mut out = Vec::new();
            for row in 0..h - 1 {
                for col in 0..w - 1 {
                    if s.mask_cell(col as u32, row as u32) {
                        out.push((min_x + col, min_y + row));
                    }
                }
            }
            out
        }

        let side = 40;
        // Занятость: кайма 3/2 плюс эллипс площадки старта 5×7 вокруг (20,20).
        let mut base = TileMask::new(side, side);
        base.border(BORDER_LO, BORDER_HI);
        base.clear_ellipse(20.0, 20.0 + HOME_Z_SHIFT, CLEAR_PAD.0, CLEAR_PAD.1);

        let cat = db();
        // Мелкий штамп, чтобы свободные места на карте 40×40 вообще были.
        let entry = cat
            .group("forests_pine_small")
            .expect("группа есть")
            .entries[0];
        let s = cat.stamp(entry.stamp).expect("штамп есть");

        let (mut stood, mut refused) = (0, 0);
        for ty in 0..side {
            for tx in 0..side {
                let mut m = base.clone();
                let got = stamp_check(&mut m, s, tx, ty, false);
                let want = cells(s, tx, ty).into_iter().all(|(x, y)| base.free(x, y));
                assert_eq!(got, want, "центр ({tx},{ty}): постановка");
                if got {
                    stood += 1;
                    // Раз встал — ни одна его клетка не была занята, и после
                    // пометки все они заняты.
                    stamp_check(&mut m, s, tx, ty, true);
                    for (x, y) in cells(s, tx, ty) {
                        assert!(!m.free(x, y), "клетка ({x},{y}) обязана быть занята");
                    }
                } else {
                    refused += 1;
                }
            }
        }
        // Тест не должен быть беззубым: и то и другое обязано встретиться.
        assert!(
            stood > 0 && refused > 0,
            "встало {stood}, отказано {refused}"
        );
        // И площадка старта обязана отказывать: центр ровно в точке не встаёт.
        assert!(!stamp_check(&mut base.clone(), s, 20, 22, false));
    }

    /// **Болота — часть раскидки, и они несут дерево.**
    ///
    /// Их нет в таблице `match-map.md` §3.7 (разведка их не мерила), но три
    /// вызова стоят в оригинале между лесами и `plain_small`
    /// (dogenerate.inc:1899-1901) с частотами полян (`:1732-1734`), а
    /// `k_swamp_1` даёт 41 дерево по правилу `initial.inc:57`.
    ///
    /// Проверяется на СВОБОДНОЙ маске, а не на готовой карте: в полном
    /// конвейере болота идут шестнадцатыми из двадцати, и к этому моменту
    /// свободное место раздроблено крупными лесами — сколько именно болот
    /// успеет встать, зависит от карты (см. перепись в `probe_layout`). Здесь
    /// проверяется ПРОВОДКА: группа найдена, частота ненулевая, узлы дерева.
    #[test]
    fn swamps_are_wired_and_carry_wood() {
        for (who, cat) in [("синтетика", db())]
            .into_iter()
            .chain(real_patterns().map(|d| ("pattern.lib", d)))
        {
            for group in ["swamp_big", "swamp_medium", "swamp_small"] {
                let map = Map::open(192, 192);
                let pts: Vec<V2> = Vec::new();
                let p = plan(&map, &pts, &[], 1, &cat);
                let mut mask = TileMask::from_map(&map);
                let mut out = MapObjects::default();
                let mut rng = Rng::new(7);
                let mut roulette = Roulette::new(&cat);
                // Частота полян `plain*problarge` при `problarge = 1`.
                setup_patterns_by_type(
                    &p,
                    &mut out,
                    &mut mask,
                    &mut rng,
                    &mut roulette,
                    group,
                    PLAIN * 6.0,
                );
                assert!(
                    !out.nodes.is_empty(),
                    "{who}/{group}: на пустой карте болото обязано встать"
                );
                assert!(
                    out.nodes.iter().all(|n| n.kind == RES_WOOD),
                    "{who}/{group}: болото несёт только дерево"
                );
            }
        }
    }

    /// Замер разведки по `pattern.lib` (`wood-stone-gathering.md` §3.11 п. 1 и
    /// `match-map.md` §3.7): `(группа, штампов, деревьев мин..макс, камней
    /// мин..макс)`. Планка **data**, допуск ноль — числа взяты перл-разбором
    /// библиотеки, а мы читаем ту же библиотеку своим парсером.
    struct Expect {
        group: &'static str,
        stamps: usize,
        trees: (usize, usize),
        stones: (usize, usize),
    }
    const fn e(
        group: &'static str,
        stamps: usize,
        trees: (usize, usize),
        stones: (usize, usize),
    ) -> Expect {
        Expect {
            group,
            stamps,
            trees,
            stones,
        }
    }
    const EXPECT: [Expect; 14] = [
        e("forests_pinefir_big", 6, (83, 235), (0, 0)),
        e("forests_spruce_big", 4, (77, 94), (0, 0)),
        e("forests_pine_big", 8, (44, 58), (0, 0)),
        e("forests_pine_big_2", 3, (44, 50), (0, 0)),
        e("forests_spruce_medium", 4, (59, 88), (0, 0)),
        e("forests_pinefir_medium", 6, (36, 66), (0, 0)),
        e("forests_pine_medium", 10, (7, 21), (0, 0)),
        e("forests_pinefir_small", 6, (24, 34), (0, 0)),
        e("forests_pine_small", 6, (1, 10), (0, 0)),
        e("stones", 7, (0, 5), (9, 18)),
        e("stoneforests", 8, (16, 31), (7, 13)),
        // Болот в таблице разведки нет — числа сняты нашим экстрактором с той
        // же библиотеки; держим их так же жёстко, чтобы правка парсера или
        // классификации `initial.inc` не прошла молча.
        e("swamp_big", 2, (41, 132), (0, 0)),
        e("swamp_medium", 20, (0, 33), (0, 0)),
        e("swamp_small", 11, (0, 5), (0, 0)),
    ];

    /// Состав штампов совпадает с замером разведки — и у настоящих штампов из
    /// `pattern.lib`, и у синтетики, которая этот замер воспроизводит.
    ///
    /// Настоящий каталог проверяется, только если рядом лежит кэш
    /// (`spec-extractor --patterns`): на машине без Steam-копии тест
    /// довольствуется синтетикой, но НЕ молчит про неё — синтетика обязана
    /// пройти те же вилки.
    #[test]
    fn stamp_composition_matches_the_scout_measurements() {
        let mut checked = 0;
        for (who, cat) in [("синтетика", db())]
            .into_iter()
            .chain(real_patterns().map(|d| ("pattern.lib", d)))
        {
            for x in EXPECT {
                let group = x.group;
                let g = cat
                    .group(group)
                    .unwrap_or_else(|| panic!("{who}: нет группы {group}"));
                assert_eq!(g.entries.len(), x.stamps, "{who}/{group}: число штампов");
                let (mut tmin, mut tmax) = (usize::MAX, 0);
                let (mut smin, mut smax) = (usize::MAX, 0);
                for e in &g.entries {
                    let s = cat.stamp(e.stamp).expect("штамп группы есть в каталоге");
                    tmin = tmin.min(s.trees());
                    tmax = tmax.max(s.trees());
                    smin = smin.min(s.stones());
                    smax = smax.max(s.stones());
                }
                assert_eq!((tmin, tmax), x.trees, "{who}/{group}: деревьев в штампе");
                assert_eq!((smin, smax), x.stones, "{who}/{group}: камней в штампе");
            }
            checked += 1;
        }
        assert!(checked >= 1);
    }

    /// **Шаг между соседними деревьями в лесу — 1.1…1.5 тайла, между камнями в
    /// россыпи — 1.4…1.6** (`wood-stone-gathering.md` §3.11 п. 1). Это и есть
    /// та геометрия, которой не давал прежний равномерный диск.
    ///
    /// Меряется тем же способом, что у разведки: медиана расстояния до
    /// ближайшего соседа СВОЕГО вида по всем узлам карты (леса стоят далеко
    /// друг от друга, поэтому ближайший сосед почти всегда внутри штампа).
    #[test]
    fn spacing_inside_forests_and_stone_patches_matches_the_measurement() {
        let map = Map::open(320, 320);
        let pts = vec![V2::from_int(80, 80), V2::from_int(240, 240)];
        let occ = [true, true];
        for (who, cat) in [("синтетика", db())]
            .into_iter()
            .chain(real_patterns().map(|d| ("pattern.lib", d)))
        {
            let nodes = generate_nodes(&plan(&map, &pts, &occ, 42, &cat));
            let wood = median_step(&nodes, RES_WOOD).expect("деревья на карте есть");
            let stone = median_step(&nodes, RES_STONE).expect("камни на карте есть");
            assert!(
                (1.1..=1.5).contains(&wood),
                "{who}: шаг между деревьями {wood}, замер 1.1…1.5"
            );
            assert!(
                (1.4..=1.6).contains(&stone),
                "{who}: шаг между камнями {stone}, замер 1.4…1.6"
            );
            // И проверка, что это НЕ равномерный диск: при такой плотности
            // узлов на всю карту (16 000 деревьев на 102 400 тайлов) равномерная
            // раскладка дала бы шаг около 0.5/sqrt(n/S) ≈ 1.3 тайла лишь при
            // условии, что деревья размазаны ровно; здесь же они собраны в
            // пятна, и ДОЛЯ ПУСТОЙ КАРТЫ обязана быть подавляющей.
            let occupied_tiles: std::collections::BTreeSet<(i32, i32)> = nodes
                .iter()
                .filter(|n| n.kind == RES_WOOD)
                .map(|n| (n.pos.x.to_num::<i32>(), n.pos.y.to_num::<i32>()))
                .collect();
            assert!(
                occupied_tiles.len() * 4 < 320 * 320,
                "{who}: деревья обязаны стоять пятнами, а не по всей карте \
                 (занято {} тайлов из 102 400)",
                occupied_tiles.len()
            );
        }
    }

    /// Габарит леса — пятно, а не точка: bbox облака деревьев одного штампа
    /// лежит между 7×6 и 24×31 тайла (замер §3.11 п. 1).
    #[test]
    fn forest_stamp_bbox_is_a_patch() {
        for (who, cat) in [("синтетика", db())]
            .into_iter()
            .chain(real_patterns().map(|d| ("pattern.lib", d)))
        {
            for x in EXPECT {
                for entry in &cat.group(x.group).expect("группа есть").entries {
                    let s = cat.stamp(entry.stamp).expect("штамп есть");
                    if s.objects.len() < 2 {
                        continue;
                    }
                    let xs: Vec<i32> = s.objects.iter().map(|o| o.x).collect();
                    let zs: Vec<i32> = s.objects.iter().map(|o| o.z).collect();
                    let w = (xs.iter().max().unwrap() - xs.iter().min().unwrap()) as f64 / 1000.0;
                    let h = (zs.iter().max().unwrap() - zs.iter().min().unwrap()) as f64 / 1000.0;
                    // Облако обязано помещаться в объявленный габарит штампа:
                    // маска — это пятно С ЗАПАСОМ вокруг объектов
                    // (`match-map.md` §3.3). Замер разведки (7×6…24×31) —
                    // ВЫБОРКА из 11 штампов; в поставке есть и крупнее
                    // (`d_frt_big_5` — 33.8×50.5 при габарите 38×57).
                    assert!(
                        w <= s.width as f64 && h <= s.height as f64,
                        "{who}/{}: облако {w}×{h} вылезло за габарит {}×{}",
                        s.name,
                        s.width,
                        s.height
                    );
                    // И не вырождено в точку — но только там, где объектов
                    // достаточно: в `forests_pine_small` есть штампы из одного
                    // и двух деревьев, у них «облако» это отрезок.
                    if s.objects.len() >= 5 {
                        assert!(
                            w > 1.0 && h > 1.0,
                            "{who}/{}: облако {w}×{h} — вырождено",
                            s.name
                        );
                    }
                }
            }
        }
    }

    /// `_misc_CheckStandPattern`: габарит откладывается от `(x - (W-1) div 2)`,
    /// а **последние строка и столбец маски не проверяются и не помечаются**
    /// (ошибка оригинала на единицу, misc.script:3431-3435).
    #[test]
    fn stamp_check_skips_the_last_row_and_column() {
        // Штамп 3×3, участвуют ВСЕ клетки (маска из нулей).
        let s = Stamp {
            name: "t".into(),
            width: 3,
            height: 3,
            mask: vec![0; 4],
            ..Stamp::default()
        };
        let mut mask = TileMask::new(10, 10);
        assert!(stamp_check(&mut mask, &s, 5, 5, false));
        stamp_check(&mut mask, &s, 5, 5, true);
        // Помечены клетки [4..5]×[4..5] — 2×2, а не 3×3.
        for y in 4..=5 {
            for x in 4..=5 {
                assert!(!mask.free(x, y), "клетка {x},{y} обязана быть занята");
            }
        }
        assert!(mask.free(6, 5), "последний столбец пропущен");
        assert!(mask.free(5, 6), "последняя строка пропущена");
        assert!(mask.free(3, 5), "клетка левее габарита свободна");

        // Занятая клетка внутри габарита валит проверку.
        let mut busy = TileMask::new(10, 10);
        busy.mark(4, 4);
        assert!(!stamp_check(&mut busy, &s, 5, 5, false));
        // А занятая клетка в пропущенном ряду — не валит.
        let mut tail = TileMask::new(10, 10);
        tail.mark(6, 6);
        assert!(stamp_check(&mut tail, &s, 5, 5, false));
    }

    /// Штамп ставится ЦЕЛИКОМ: объекты садятся на дробные позиции от центра, и
    /// несколько узлов могут попасть в один тайл (`match-map.md` §3.3).
    #[test]
    fn stamp_objects_land_on_fractional_positions() {
        let s = Stamp {
            name: "t".into(),
            width: 3,
            height: 3,
            mask: vec![0; 4],
            objects: vec![
                data::patterns::StampObject {
                    matrix: None,
                    kind: data::patterns::STAMP_WOOD,
                    art: data::patterns::art_index("spruce1"),
                    x: 250,
                    z: -1500,
                },
                data::patterns::StampObject {
                    matrix: None,
                    kind: STAMP_STONE,
                    art: data::patterns::art_index("stones3"),
                    x: 300,
                    z: -1400,
                },
            ],
            ..Stamp::default()
        };
        let mut out = MapObjects::default();
        let mut rng = Rng::new(1);
        assert_eq!(stamp_objects(&mut out, (64, 64), &s, 10, 10, &mut rng), 2);
        let nodes = out.nodes;
        // Центр тайла 10 — это 10.5, дальше смещение из штампа.
        assert_eq!(nodes[0].pos.x.to_num::<f64>(), 10.75);
        assert_eq!(nodes[0].pos.y.to_num::<f64>(), 9.0);
        assert_eq!(nodes[0].kind, RES_WOOD);
        assert_eq!(nodes[1].kind, RES_STONE);
        assert_eq!(nodes[1].hits, STONE_HITS);
        // Порода штампа доезжает до узла: ель остаётся елью, а россыпь
        // `stones3` — россыпью (баги владельца 11 и 12).
        assert_eq!(
            data::patterns::art_base(nodes[0].art),
            Some("spruce1"),
            "порода дерева потерялась по дороге"
        );
        assert_eq!(data::patterns::art_base(nodes[1].art), Some("stones3"));
        // Оба узла — в одном тайле (10, 9): решётка одна на тайл, а узлов два.
        assert_eq!(
            nodes[0].pos.x.to_num::<i32>(),
            nodes[1].pos.x.to_num::<i32>()
        );
        assert_eq!(
            nodes[0].pos.y.to_num::<i32>(),
            nodes[1].pos.y.to_num::<i32>()
        );
    }

    /// Декор штампа ложится в свой список и НЕ трогает поток случайности:
    /// раскладка узлов у штампа с травой и без травы совпадает до числа
    /// (`ground-decor.md` §5, п. 1).
    #[test]
    fn decor_goes_aside_and_spends_no_rolls() {
        let wood = data::patterns::StampObject {
            matrix: None,
            kind: data::patterns::STAMP_WOOD,
            art: data::patterns::art_index("pine1"),
            x: 0,
            z: 0,
        };
        let grass = data::patterns::StampObject {
            matrix: None,
            kind: STAMP_DECOR,
            art: data::patterns::art_index("plantain"),
            x: -500,
            z: 250,
        };
        let stamp = |objects: Vec<data::patterns::StampObject>| Stamp {
            name: "t".into(),
            width: 3,
            height: 3,
            mask: vec![0; 4],
            objects,
            ..Stamp::default()
        };
        // Один и тот же ГПСЧ на оба штампа: если бы трава бросала, второй
        // прогон получил бы другой запас дерева.
        let mut bare_out = MapObjects::default();
        let mut bare_rng = Rng::new(7);
        let bare = stamp(vec![wood, wood]);
        assert_eq!(
            stamp_objects(&mut bare_out, (64, 64), &bare, 10, 10, &mut bare_rng),
            2
        );
        let mut mixed_out = MapObjects::default();
        let mut mixed_rng = Rng::new(7);
        let mixed = stamp(vec![grass, wood, grass, wood, grass]);
        assert_eq!(
            stamp_objects(&mut mixed_out, (64, 64), &mixed, 10, 10, &mut mixed_rng),
            2,
            "декор в счёт ресурсных объектов не идёт"
        );
        assert_eq!(
            bare_out.nodes, mixed_out.nodes,
            "трава сдвинула раскладку узлов — значит потратила бросок"
        );
        assert_eq!(mixed_out.decor.len(), 3);
        assert_eq!(
            data::patterns::art_base(mixed_out.decor[0].art),
            Some("plantain")
        );
        // Смещение из штампа то же, что у ресурсных объектов: центр тайла 10
        // это 10.5, дальше тысячные тайла.
        assert_eq!(mixed_out.decor[0].pos.x.to_num::<f64>(), 10.0);
        assert_eq!(mixed_out.decor[0].pos.y.to_num::<f64>(), 10.75);
        assert!(bare_out.decor.is_empty());
    }

    /// **Настоящая библиотека: сколько узлов убирает пост-проход «в одной
    /// точке» и не вылезает ли что-нибудь за карту.**
    ///
    /// Синтетические штампы соседних позиций не дают вовсе, а вопрос стоит
    /// про живую раскладку. Числа печатаются (`-- --nocapture`), проверяются
    /// свойства: после [`generate_objects`] двух узлов внутри `epsilon`
    /// (`misc.script:3749`) нет и ни один объект окружения не лежит вне
    /// прямоугольника карты. Без Steam-копии кэша нет — тест пропускается.
    #[test]
    fn real_map_post_passes_census() {
        let Some(db) = real_patterns() else {
            return;
        };
        let map = Map::open(192, 192);
        let pts = points();
        let occ = [true, true];
        let (w, h) = (192.0, 192.0);
        for seed in [1u64, 13, 777] {
            let out = generate_objects(&plan(&map, &pts, &occ, seed, &db));
            println!(
                "сид {seed}: узлов {}, декора {}, в одной точке убрано {}",
                out.nodes.len(),
                out.decor.len(),
                out.deduped
            );
            let mut by_x: Vec<V2> = out.nodes.iter().map(|n| n.pos).collect();
            by_x.sort_by_key(|p| p.x.to_bits());
            for (i, a) in by_x.iter().enumerate() {
                for b in &by_x[i + 1..] {
                    if b.x - a.x >= sim::mapfix::ONE_POINT_EPS {
                        break;
                    }
                    assert!(
                        !sim::mapfix::in_one_point(*a, *b),
                        "сид {seed}: два узла в одной точке {a:?}"
                    );
                }
            }
            for (x, y) in out
                .nodes
                .iter()
                .map(|n| n.pos)
                .chain(out.decor.iter().map(|d| d.pos))
                .map(|p| (p.x.to_num::<f64>(), p.y.to_num::<f64>()))
            {
                assert!(
                    x >= 0.0 && y >= 0.0 && x < w && y < h,
                    "сид {seed}: объект окружения вне карты: {x},{y}"
                );
            }
        }
    }

    /// Настоящая библиотека: декор доезжает до карты и его БОЛЬШЕ, чем
    /// деревьев с камнями (74 % содержимого групп полян, `ground-decor.md`
    /// §3). Без Steam-копии кэша нет — тест пропускается.
    #[test]
    fn real_map_gets_more_decor_than_nodes() {
        let Some(db) = real_patterns() else {
            return;
        };
        let map = Map::open(192, 192);
        let pts = points();
        let occ = [true, true];
        let out = generate_objects(&plan(&map, &pts, &occ, 20260828, &db));
        assert!(
            !out.decor.is_empty(),
            "карта осталась голой: декор до неё не доехал"
        );
        assert!(
            out.decor.len() > out.nodes.len() / 2,
            "декора {} на {} узлов — меньше, чем в оригинале",
            out.decor.len(),
            out.nodes.len()
        );
        // Порода известна у каждого: `0` — это «не знаю, чем рисовать».
        assert!(out.decor.iter().all(|d| d.art != 0));
    }

    /// Перепись лиственных в живой `pattern.lib`: сколько их вообще может
    /// поставить генератор. Число нужно затем, чтобы «зима вырубает лес» не
    /// оказалось вырубкой пустого множества.
    #[test]
    fn real_pattern_lib_leaftree_census() {
        let Some(db) = real_patterns() else {
            return;
        };
        let mut per_species: std::collections::BTreeMap<&str, usize> =
            std::collections::BTreeMap::new();
        for name in data::patterns::RESOURCE_GROUPS {
            let Some(g) = db.group(name) else { continue };
            for e in &g.entries {
                let Some(s) = db.stamp(e.stamp) else { continue };
                for o in &s.objects {
                    if sim::season::winter_destroys_art(o.art) {
                        *per_species
                            .entry(data::patterns::art_base(o.art).unwrap_or("?"))
                            .or_default() += 1;
                    }
                }
            }
        }
        // Те же 23 + 1 + 1 + 1 = 26 записей, что стоят в комментариях
        // `data::patterns::ENV_ART`; `leaftree.1` в ресурсных группах не
        // встречается вовсе, хотя `objects/env/leaftree1.prop` в игре есть.
        assert_eq!(
            per_species.into_iter().collect::<Vec<_>>(),
            [
                ("leaftree", 23),
                ("leaftree.2", 1),
                ("leaftree.3", 1),
                ("leaftree.4", 1)
            ]
        );
    }

    /// Зима = та же летняя раскладка МИНУС лиственные
    /// (`dogenerate.inc:1975-1981`).
    ///
    /// Проверяется главное следствие «прохода поверх»: сид один, значит все
    /// остальные объекты стоят на тех же местах бит-в-бит — вырубка идёт
    /// последней и потока случайности не трогает. Без Steam-копии кэша
    /// штампов нет, лиственных в синтетике тоже нет — тест пропускается.
    #[test]
    fn winter_map_is_the_summer_map_minus_the_leaftrees() {
        let Some(db) = real_patterns() else {
            return;
        };
        let map = Map::open(192, 192);
        let pts = points();
        let occ = [true, true];
        let summer = generate_objects(&plan(&map, &pts, &occ, 20260905, &db));
        let winter = generate_objects(&MapPlan {
            season: sim::start::SEASON_WINTER,
            ..plan(&map, &pts, &occ, 20260905, &db)
        });
        let leaf = summer
            .nodes
            .iter()
            .filter(|n| sim::season::winter_destroys_node(n))
            .count();
        assert!(
            leaf > 0,
            "на летней карте нет ни одного лиственного — проверять нечего"
        );
        assert_eq!(summer.frozen, 0);
        assert_eq!(winter.frozen, leaf);
        assert_eq!(
            winter.decor.len(),
            summer.decor.len(),
            "декор зима не трогает"
        );
        let kept: Vec<ResourceNode> = summer
            .nodes
            .iter()
            .filter(|n| !sim::season::winter_destroys_node(n))
            .cloned()
            .collect();
        assert_eq!(winter.nodes, kept);
    }

    #[test]
    #[ignore = "зонд: печатает сводку раскладки, ничего не проверяет"]
    fn probe_layout() {
        let map = Map::open(320, 320);
        let pts = vec![V2::from_int(80, 80), V2::from_int(240, 240)];
        let occ = [true, true];
        let pats = db();
        let nodes = generate_nodes(&plan(&map, &pts, &occ, 42, &pats));
        let wood = nodes.iter().filter(|n| n.kind == RES_WOOD).count();
        let stone = nodes.iter().filter(|n| n.kind == RES_STONE).count();
        let mut rng = Rng::new(1);
        let probs = free_modifiers(&TileMask::from_map(&map), &map, &mut rng);
        println!("prob* (small/mid/large/huge): {probs:?}");
        // Рельеф: сколько штампов каждой группы встало и что стало с картой.
        if let Some(cat) = real_patterns() {
            for relief in 0..5u8 {
                let mut p = plan(&map, &pts, &occ, 42, &cat);
                p.relief_type = relief;
                let out = generate_objects(&p);
                let mut m = map.clone();
                apply_stamps(&mut m, &cat, &out.stamps);
                let mut by_group: Vec<(String, usize)> = Vec::new();
                for st in &out.stamps {
                    let Some(g) = cat
                        .groups
                        .iter()
                        .find(|g| g.entries.iter().any(|e| e.stamp == st.stamp))
                    else {
                        continue;
                    };
                    if !data::patterns::RELIEF_GROUPS.contains(&g.name.as_str()) {
                        continue;
                    }
                    match by_group.iter_mut().find(|(n, _)| *n == g.name) {
                        Some((_, n)) => *n += 1,
                        None => by_group.push((g.name.clone(), 1)),
                    }
                }
                let (lo, hi) = height_range(&m);
                println!(
                    "рельеф {relief}: штампов {:?}, высоты {lo}..{hi}, занято полуклеток {}",
                    by_group,
                    blocked_half_cells(&m)
                );
            }
        }
        println!("узлов {}: дерево {wood}, камень {stone}", nodes.len());
        println!("медиана шага дерева: {:?}", median_step(&nodes, RES_WOOD));
        println!("медиана шага камня:  {:?}", median_step(&nodes, RES_STONE));
        // Перепись по группам: сколько узлов дала каждая из двадцати.
        for cat in [db()].into_iter().chain(real_patterns()) {
            let p = plan(&map, &pts, &occ, 42, &cat);
            let mut mask = TileMask::from_map(&map);
            let mut out = MapObjects::default();
            let mut rng = Rng::new(1);
            let probs = free_modifiers(&mask, &map, &mut rng);
            let mut roulette = Roulette::new(&cat);
            let [small, mid, large, _] = probs;
            for (group, freq) in [
                ("forests_pinefir_big", FRS_BIG * small / 8.0),
                ("forests_spruce_big", FRS_BIG * small / 8.0),
                ("forests_pine_big", FRS_BIG * small / 8.0),
                ("forests_pine_big_2", FRS_BIG * small / 8.0),
                ("stones", STN1 * small),
                ("plain_big", PLAIN * large),
                ("plain_medium", PLAIN * 2.0 * mid),
                ("forests_spruce_medium", FRS_MID * mid / 6.0),
                ("forests_pinefir_medium", FRS_MID * mid / 6.0),
                ("forests_pine_medium", FRS_MID * mid / 6.0),
                ("stones", STN2 * small),
                ("plain_big", PLAIN * large),
                ("plain_medium", PLAIN * 2.0 * mid),
                ("forests_pinefir_small", FRS_SMALL * large / 4.0),
                ("forests_pine_small", FRS_SMALL * large / 4.0),
                ("swamp_big", PLAIN * large),
                ("swamp_medium", PLAIN * 2.0 * mid),
                ("swamp_small", PLAIN * 6.0 * small),
                ("plain_small", PLAIN * 6.0 * small),
            ] {
                let before = out.nodes.len();
                setup_patterns_by_type(
                    &p,
                    &mut out,
                    &mut mask,
                    &mut rng,
                    &mut roulette,
                    group,
                    freq,
                );
                println!("  {group:<24} +{} узлов", out.nodes.len() - before);
            }
            let busy = mask.occ.iter().filter(|o| **o).count();
            println!(
                "  --- итого {} узлов, занято {busy} тайлов из {} ({} %)",
                out.nodes.len(),
                mask.occ.len(),
                busy * 100 / mask.occ.len()
            );
        }
        // И то же самое на настоящих штампах, если кэш есть.
        if let Some(real) = real_patterns() {
            let nodes = generate_nodes(&plan(&map, &pts, &occ, 42, &real));
            let wood = nodes.iter().filter(|n| n.kind == RES_WOOD).count();
            let stone = nodes.iter().filter(|n| n.kind == RES_STONE).count();
            println!(
                "НАСТОЯЩИЕ: узлов {}: дерево {wood}, камень {stone}",
                nodes.len()
            );
            println!("медиана шага дерева: {:?}", median_step(&nodes, RES_WOOD));
            println!("медиана шага камня:  {:?}", median_step(&nodes, RES_STONE));
        }
    }

    /// Сгенерированная карта несёт РАЗНЫЕ породы, а не один вид на весь лес.
    ///
    /// Это сторож бага владельца 12 («вид деревьев другой») и 11 («цвет и
    /// структура залежей камня другая»): у оригинала штампы набраны из сосны
    /// `pine1`, сосенки `pinesmall1`, ели `spruce1`, ёлочки `firsmall1`, дуба
    /// и сухостоя, а камень — из россыпей `stones1..stones10` и
    /// `smallstones*`. Объекта `landstone`, которым мы рисовали ВЕСЬ камень,
    /// в ресурсных штампах игры нет вовсе.
    #[test]
    fn generated_map_carries_several_species_of_wood_and_stone() {
        let Some(db) = real_patterns() else {
            eprintln!("skip: нет asset-cache/patterns.bin");
            return;
        };
        let map = Map::open(256, 256);
        let pts = vec![V2::new(Fx::from_num(64), Fx::from_num(64))];
        let occ = vec![true];
        let nodes = generate_nodes(&plan(&map, &pts, &occ, 20260828, &db));
        let names = |kind: u8| -> std::collections::BTreeSet<&str> {
            nodes
                .iter()
                .filter(|n| n.kind == kind)
                .filter_map(|n| data::patterns::art_base(n.art))
                .collect()
        };
        let wood = names(RES_WOOD);
        let stone = names(RES_STONE);
        assert!(
            wood.len() >= 4,
            "лес карты набран из {} пород: {wood:?}",
            wood.len()
        );
        assert!(
            stone.len() >= 2,
            "камень карты набран из {} пород: {stone:?}",
            stone.len()
        );
        // Породы дерева и камня не путаются местами.
        for n in nodes.iter().filter(|n| !n.is_deposit()) {
            let Some(art) = data::patterns::art_base(n.art) else {
                continue;
            };
            let want = match n.kind {
                RES_WOOD => data::patterns::STAMP_WOOD,
                RES_STONE => data::patterns::STAMP_STONE,
                _ => panic!("порода у узла вида {}: {art}", n.kind),
            };
            assert_eq!(data::patterns::art_kind(n.art), want, "{art}");
        }
        // У ЗАЛЕЖИ то же поле держит поставленный штамп, а не породу: какой
        // из пяти выпал, знает только генератор (баг владельца 16).
        let mines: Vec<&ResourceNode> = nodes.iter().filter(|n| n.is_deposit()).collect();
        assert!(!mines.is_empty(), "залежей на карте нет вовсе");
        let stamps: std::collections::BTreeSet<&str> = mines
            .iter()
            .filter_map(|n| data::patterns::mine_stamp_name(n.art))
            .collect();
        // Рулетка гасит частоту впятеро за успех, поэтому пять залежей одного
        // ресурса подряд одним штампом не выходят.
        assert!(
            stamps.len() >= 3,
            "все залежи карты — из {} штампов: {stamps:?}",
            stamps.len()
        );
        assert!(
            mines
                .iter()
                .all(|n| data::patterns::mine_stamp_name(n.art).is_some()),
            "у залежи не записан штамп"
        );
        // Штамп отвечает своему ресурсу: золото — `mng_*`, железо — `mni_*`.
        for n in &mines {
            let name = data::patterns::mine_stamp_name(n.art).expect("штамп есть");
            let want = match n.kind {
                RES_GOLD => "mng_",
                RES_IRON => "mni_",
                _ => "mnc_",
            };
            assert!(name.starts_with(want), "{} у вида {}", name, n.kind);
        }
    }

    /// Залежь занимает МАСКУ ШТАМПА, а не диск радиуса 2.
    ///
    /// Это сторож бага владельца 16 («вокруг шахт нет ёлок»): у оригинала
    /// `_misc_CheckStandPatternExt` метит всю участвующую маску 8×10
    /// (`misc.script:3516-3521`), поэтому лес и камни к воронке вплотную не
    /// подходят. Мы метили диск [`NODE_CLEAR`] — впятеро меньше площади, и
    /// сосны с ёлками вставали прямо на края чаши.
    #[test]
    fn mine_takes_the_whole_stamp_mask_not_a_small_disc() {
        let Some(db) = real_patterns() else {
            eprintln!("skip: нет asset-cache/patterns.bin");
            return;
        };
        let map = Map::open(96, 96);
        let pts = vec![V2::new(Fx::from_num(48), Fx::from_num(48))];
        let occ = vec![true];
        let plan = plan(&map, &pts, &occ, 7, &db);
        let mut mask = TileMask::new(96, 96);
        let mut out = MapObjects::default();
        let mut rng = Rng::new(7);
        let mut roulette = Roulette::new(&db);
        let before = mask.occ.iter().filter(|b| **b).count();
        assert!(mine_block(
            &plan,
            &mut out,
            &mut mask,
            &mut rng,
            &mut roulette,
            (48.0, 48.0),
            "mng",
            RES_GOLD,
            10.0,
            2.0,
        ));
        let after = mask.occ.iter().filter(|b| **b).count();
        let marked = after - before;
        // Габарит всех пятнадцати штампов залежей — 8×10, последняя строка и
        // столбец в проверке не участвуют (`stamp_check`), значит потолок
        // 7×9 = 63 клетки; диск `NODE_CLEAR = 2` дал бы 13.
        assert!(
            (30..=63).contains(&marked),
            "залежь пометила {marked} клеток — это не маска штампа 8×10"
        );
        // Записан штамп, а вокруг встали его собственные объекты.
        let mine = out.nodes.iter().find(|n| n.is_deposit()).expect("залежь");
        let name = data::patterns::mine_stamp_name(mine.art).expect("штамп записан");
        assert!(name.starts_with("mng_"), "{name}");
    }

    /// Настоящий каталог штампов из кэша, если он есть. Путь считается от
    /// КОРНЯ репозитория: `cargo test` запускает тест с рабочим каталогом
    /// пакета, а кэш лежит в корне (как и `asset-cache/terrainwater.bin`).
    fn real_patterns() -> Option<PatternDb> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        PatternDb::load(&root.join(data::patterns::CACHE_PATH)).ok()
    }

    #[test]
    fn stamp_matrices_follow_instances_without_spending_rolls() {
        use data::patterns::{StampMatrix, StampObject, HEIGHT_ONE_BITS as ONE, STAMP_WOOD};
        let obj = |kind, x, scale| StampObject {
            kind,
            x,
            z: 0,
            art: data::patterns::art_index(if kind == STAMP_WOOD {
                "terrainmeshdesert1"
            } else {
                "terrainmesh1"
            }),
            matrix: Some(StampMatrix {
                scaling: [scale; 3],
                direction: [0, ONE, 0],
                up: [ONE, 0, 0],
            }),
        };
        let mut stamp = Stamp {
            objects: vec![
                obj(STAMP_WOOD, 0, ONE / 2),
                obj(STAMP_DECOR, 1000, ONE / 3),
                obj(STAMP_WOOD, 2000, ONE / 4),
                obj(STAMP_DECOR, 3000, ONE / 5),
            ],
            ..Stamp::default()
        };
        let place = |s: &Stamp| {
            let mut rng = Rng::new(42);
            let mut out = MapObjects::default();
            assert_eq!(stamp_objects(&mut out, (64, 64), s, 10, 10, &mut rng), 2);
            (out, rng)
        };
        let (mut out, rng) = place(&stamp);
        for i in 0..2 {
            assert_eq!(out.nodes[i].matrix, stamp.objects[2 * i].matrix);
            assert_eq!(out.decor[i].matrix, stamp.objects[2 * i + 1].matrix);
        }
        for o in &mut stamp.objects {
            o.matrix = None;
        }
        let (old, old_rng) = place(&stamp);
        assert_eq!(rng, old_rng);
        for node in &mut out.nodes {
            node.matrix = None;
        }
        for decor in &mut out.decor {
            decor.matrix = None;
        }
        assert_eq!(old.nodes, out.nodes);
        assert_eq!(old.decor, out.decor);
    }

    #[test]
    fn real_stamp_transform_preserves_seeded_map_layout_and_hits() {
        let Some(mut db) = real_patterns() else {
            eprintln!("skip: нет asset-cache/patterns.bin");
            return;
        };
        let map = Map::open(320, 320);
        let pts = [V2::from_int(80, 80), V2::from_int(240, 240)];
        let layout = |db: &PatternDb| generate_objects(&plan(&map, &pts, &[true, true], 42, db));
        let mut out = layout(&db);
        assert!(out.nodes.iter().any(|n| n.matrix.is_some()));
        assert!(out.decor.iter().any(|d| d.matrix.is_some()));
        for o in db.stamps.iter_mut().flat_map(|s| &mut s.objects) {
            o.matrix = None;
        }
        let old = layout(&db);
        for n in &mut out.nodes {
            n.matrix = None;
        }
        for d in &mut out.decor {
            d.matrix = None;
        }
        assert_eq!(old.stamps, out.stamps);
        assert_eq!(old.nodes, out.nodes);
        assert_eq!(old.decor, out.decor);
    }

    /// N-K134: сравниваем полные раскладки с одним каталогом и сидом.
    /// Воспроизводим только усечение весов до тысячных из кэша v5.
    #[test]
    fn precise_frequencies_change_the_real_layout() {
        let Some(db) = real_patterns() else {
            eprintln!("skip: нет asset-cache/patterns.bin");
            return;
        };
        let mut old = db.clone();
        let step = data::patterns::FREQ_MICRO / 1000;
        let mut changed = 0;
        for entry in old.groups.iter_mut().flat_map(|g| &mut g.entries) {
            if entry.freq_micro % step != 0 {
                entry.freq_micro = entry.freq_micro / step * step;
                changed += 1;
            }
        }
        // generator.cfg:251–271,312–384 — 5 + 7 весов с четвёртым знаком.
        assert_eq!(changed, 12);
        let map = Map::open(320, 320);
        let pts = [V2::from_int(80, 80), V2::from_int(240, 240)];
        let layout = |db| {
            let out = generate_objects(&plan(&map, &pts, &[true, true], 42, db));
            let mut terrain = map.clone();
            apply_stamps(&mut terrain, db, &out.stamps);
            (out.stamps, terrain)
        };
        let (before, old_map) = layout(&old);
        let (after, new_map) = layout(&db);
        assert!(before != after, "совпали все постановки");
        let mut vertices = 0;
        for z in 0..=map.height() as i32 {
            for x in 0..=map.width() as i32 {
                if old_map.height_at_vertex(x, z) != new_map.height_at_vertex(x, z) {
                    vertices += 1;
                }
            }
        }
        eprintln!(
            "штампов {} → {}, изменилось высот: {vertices}",
            before.len(),
            after.len()
        );
        assert!(vertices > 0, "разные штампы дали одинаковый рельеф");
    }

    /// Медиана расстояния до ближайшего соседа того же вида — та же величина
    /// `nn`, которой разведка мерила штампы (`wood-stone-gathering.md` §3.11).
    fn median_step(nodes: &[ResourceNode], kind: u8) -> Option<f64> {
        let pts: Vec<(f64, f64)> = nodes
            .iter()
            .filter(|n| n.kind == kind)
            .map(|n| (n.pos.x.to_num::<f64>(), n.pos.y.to_num::<f64>()))
            .collect();
        if pts.len() < 2 {
            return None;
        }
        let mut nn: Vec<f64> = pts
            .iter()
            .map(|a| {
                pts.iter()
                    .filter(|b| **b != *a)
                    .map(|b| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt())
                    .fold(f64::INFINITY, f64::min)
            })
            .collect();
        nn.sort_by(|a, b| a.partial_cmp(b).expect("расстояния конечны"));
        Some(nn[nn.len() / 2])
    }

    // ---- Рельеф (кирпич N-K86) ------------------------------------------

    /// Штамп по имени из живого каталога.
    fn real_stamp(db: &PatternDb, name: &str) -> Option<data::patterns::Stamp> {
        db.stamps.iter().find(|s| s.name == name).cloned()
    }

    /// Занятых полуклеток на карте (тег не ноль в слое юнитов).
    fn blocked_half_cells(map: &Map) -> usize {
        let mut n = 0;
        for hz in 0..map.half_height() {
            for hx in 0..map.half_width() {
                if map.tag(hx, hz, sim::map::Layer::Units) != sim::map::TAG_NONE {
                    n += 1;
                }
            }
        }
        n
    }

    /// Самая высокая и самая низкая вершина карты.
    fn height_range(map: &Map) -> (sim::fx::Fx, sim::fx::Fx) {
        let mut lo = sim::fx::Fx::ZERO;
        let mut hi = sim::fx::Fx::ZERO;
        for z in 0..=map.height() as i32 {
            for x in 0..=map.width() as i32 {
                let h = map.height_at_vertex(x, z);
                lo = lo.min(h);
                hi = hi.max(h);
            }
        }
        (lo, hi)
    }

    /// Полуклетки, достижимые от края карты по проходимым (тег `0` в слое
    /// юнитов), четырёхсвязно. Нужна, чтобы проверить, что кольцо обрыва
    /// плато — кольцо С РАЗРЫВОМ: на вершину есть путь снаружи (спека §8.3).
    fn reachable_from_edge(map: &Map) -> Vec<bool> {
        let (w, h) = (map.half_width(), map.half_height());
        let mut seen = vec![false; (w * h) as usize];
        let free = |hx: i32, hz: i32| map.tag(hx, hz, sim::map::Layer::Units) == sim::map::TAG_NONE;
        let mut stack = vec![(0i32, 0i32)];
        seen[0] = true;
        assert!(free(0, 0), "угол карты обязан быть свободен");
        while let Some((hx, hz)) = stack.pop() {
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (nx, nz) = (hx + dx, hz + dz);
                if nx < 0 || nz < 0 || nx >= w || nz >= h {
                    continue;
                }
                let i = (nz * w + nx) as usize;
                if seen[i] || !free(nx, nz) {
                    continue;
                }
                seen[i] = true;
                stack.push((nx, nz));
            }
        }
        seen
    }

    /// Спека §8.3: по холму ходят, на плато — нет. У `hil1` в печёной коллизии
    /// НОЛЬ занятых полуклеток при высоте 2.50985 тайла (`3.8613024 · 0.65`,
    /// §4.2; вывод из уклона дал бы 203 занятых тайла), у `plt1` — 1 440
    /// занятых полуклеток, и это кольцо обрыва С РАЗРЫВОМ: на вершину плато
    /// есть путь снаружи.
    ///
    /// Числа — из самих `.pattern`, поэтому тест заодно сторожит раскладку
    /// файла: сдвинься смещение блока коллизии, и они разъедутся. Высота
    /// вершины сторожит ТОЧНОСТЬ `HeightFieldScale`: усечение до тысячных
    /// (`0.649`) даёт 2.50598 и здесь падает.
    #[test]
    fn hill_is_walkable_and_plateau_is_not() {
        let Some(db) = real_patterns() else {
            eprintln!("skip: нет asset-cache/patterns.bin");
            return;
        };
        let (Some(hil), Some(plt)) = (real_stamp(&db, "hil1"), real_stamp(&db, "plt1")) else {
            eprintln!("skip: в кэше нет hil1/plt1");
            return;
        };
        let mut m = Map::open(120, 120);
        m.stand_pattern(&hil, 60, 60);
        assert_eq!(
            blocked_half_cells(&m),
            0,
            "холм обязан остаться проходимым целиком"
        );
        // Высота холма после `HeightFieldScale = 0.649999976158142`
        // (`pattern.lib:33094`): 3.8613024 · 0.65 = 2.50985 тайла (§4.2).
        let (_, top) = height_range(&m);
        let want = sim::fx::Fx::from_num(2.509_85_f64);
        let eps = sim::fx::Fx::from_num(1e-4_f64);
        assert!(
            (top - want).abs() < eps,
            "вершина холма {top}, ждали 2.50985 тайла (±1e-4)"
        );

        let mut m = Map::open(120, 120);
        m.stand_pattern(&plt, 60, 60);
        // Спека §8.3: у `plt1` ровно 1 440 занятых полуклеток.
        assert_eq!(blocked_half_cells(&m), 1_440, "кольцо обрыва `plt1`");
        // Кольцо с РАЗРЫВОМ: на вершину плато поднимаются по пандусу, значит
        // центр штампа достижим от края карты, не пересекая занятых клеток.
        let seen = reachable_from_edge(&m);
        let (cx, cz) = (60 * sim::map::HALF_PER_TILE, 60 * sim::map::HALF_PER_TILE);
        assert!(
            seen[(cz * m.half_width() + cx) as usize],
            "на вершину `plt1` нет пути снаружи — кольцо обрыва без пандуса"
        );
        let (_, top) = height_range(&m);
        assert!(
            top > sim::fx::Fx::from_num(3),
            "столовая гора `plt1` высотой 3.5 тайла, вышло {top}"
        );
    }

    /// Спека §8.5: залежь рельеф не трогает — поле высот `mng_*` нулевое,
    /// печёная коллизия пустая, карта после штампа побитово та же.
    #[test]
    fn mine_stamp_leaves_the_relief_alone() {
        let Some(db) = real_patterns() else {
            eprintln!("skip: нет asset-cache/patterns.bin");
            return;
        };
        let Some(mng) = real_stamp(&db, "mng_1") else {
            eprintln!("skip: в кэше нет mng_1");
            return;
        };
        let mut m = Map::open(64, 64);
        let before = m.clone();
        m.stand_pattern(&mng, 32, 32);
        assert!(m == before, "залежь подняла рельеф");
    }

    /// «Вид рельефа» из лобби доезжает до карты: тег 1 (холмистый, hil
    /// 0.000125 против 0.000035 у тега 4) обязан дать больше штампов холмов,
    /// а тег 3 (mnt 0.000120 против 0.000002 у тега 1) — больше гор.
    #[test]
    fn relief_type_changes_what_grows_on_the_map() {
        let Some(db) = real_patterns() else {
            eprintln!("skip: нет asset-cache/patterns.bin");
            return;
        };
        let map = Map::open(320, 320);
        let pts = vec![V2::from_int(80, 80), V2::from_int(240, 240)];
        let occ = [true, true];
        let count = |relief: u8, groups: &[&str]| {
            let mut p = plan(&map, &pts, &occ, 7, &db);
            p.relief_type = relief;
            let out = generate_objects(&p);
            let want: Vec<u32> = groups
                .iter()
                .filter_map(|g| db.group(g))
                .flat_map(|g| g.entries.iter().map(|e| e.stamp))
                .collect();
            out.stamps
                .iter()
                .filter(|s| want.contains(&s.stamp))
                .count()
        };
        let hills1 = count(1, &["hills_dark", "hills_light"]);
        let hills4 = count(4, &["hills_dark", "hills_light"]);
        assert!(
            hills1 > hills4,
            "холмистый рельеф дал {hills1} холмов, скалистый — {hills4}"
        );
        let mnt3 = count(3, &["mountains"]);
        let mnt1 = count(1, &["mountains"]);
        assert!(
            mnt3 > mnt1,
            "горный рельеф дал {mnt3} гор, холмистый — {mnt1}"
        );
    }

    /// Карта с рельефом воспроизводится по сиду: тот же сид — те же штампы в
    /// том же порядке и та же карта высот и коллизии.
    #[test]
    fn relief_is_reproducible_by_seed() {
        let Some(db) = real_patterns() else {
            eprintln!("skip: нет asset-cache/patterns.bin");
            return;
        };
        let base = Map::open(256, 256);
        let pts = vec![V2::from_int(64, 64), V2::from_int(192, 192)];
        let occ = [true, true];
        let run = || {
            let p = plan(&base, &pts, &occ, 2026, &db);
            let out = generate_objects(&p);
            let mut m = base.clone();
            apply_stamps(&mut m, &db, &out.stamps);
            (out.stamps, m)
        };
        let (a_stamps, a_map) = run();
        let (b_stamps, b_map) = run();
        assert_eq!(a_stamps, b_stamps);
        assert!(
            a_map == b_map,
            "карта после рельефа разошлась на том же сиде"
        );
        assert!(a_map != base, "генератор не положил ни одного штампа");
        assert!(
            blocked_half_cells(&a_map) > 0,
            "печёной коллизии на карте нет"
        );
        // Диапазон библиотеки — от -3.08 (дно оврага) до 3.79 тайла
        // (`terrain-relief.md` §4.2); за него карта выходить не должна.
        let (lo, hi) = height_range(&a_map);
        assert!(
            hi > sim::fx::Fx::ZERO && hi < sim::fx::Fx::from_num(4),
            "самая высокая точка карты {hi}"
        );
        assert!(
            lo > sim::fx::Fx::from_num(-4),
            "самая низкая точка карты {lo}"
        );
    }

    /// Рельеф стоит СВОИМ блоком между окрестностями стартовых точек и
    /// кольцами шахт с лесами (dogenerate.inc:1743-1766): восемь групп подряд,
    /// после них раскладка продолжается. Домашние лес и камень стартовой
    /// точки (`RandomStartingPoints`, `:1615`) идут ДО рельефа — поэтому
    /// сравнивать «первый лес» с «первым рельефом» нельзя.
    #[test]
    fn relief_stands_as_one_block_before_the_rest() {
        let Some(db) = real_patterns() else {
            eprintln!("skip: нет asset-cache/patterns.bin");
            return;
        };
        let map = Map::open(320, 320);
        let pts = vec![V2::from_int(80, 80), V2::from_int(240, 240)];
        let occ = [true, true];
        let out = generate_objects(&plan(&map, &pts, &occ, 11, &db));
        let group_of = |stamp: u32| -> Option<&str> {
            db.groups
                .iter()
                .find(|g| g.entries.iter().any(|e| e.stamp == stamp))
                .map(|g| g.name.as_str())
        };
        let relief_at: Vec<usize> = out
            .stamps
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                group_of(s.stamp).is_some_and(|g| data::patterns::RELIEF_GROUPS.contains(&g))
            })
            .map(|(i, _)| i)
            .collect();
        assert!(relief_at.len() > 8, "рельефа на карте почти нет");
        let (first, last) = (relief_at[0], relief_at[relief_at.len() - 1]);
        assert_eq!(
            last - first + 1,
            relief_at.len(),
            "рельеф разорван чужими штампами: {first}..{last}"
        );
        assert!(
            last + 1 < out.stamps.len(),
            "после рельефа не встало ничего"
        );
    }

    // ---- Пустыня (кирпич N-K133, docs/spec/mapgen-desert.md) -------------

    /// План той же партии, но пустынной (`gen.season = 3`).
    fn desert_plan<'a>(
        map: &'a Map,
        pts: &'a [V2],
        occ: &'a [bool],
        seed: u64,
        patterns: &'a PatternDb,
    ) -> MapPlan<'a> {
        let mut p = plan(map, pts, occ, seed, patterns);
        p.season = sim::start::SEASON_DESERT;
        p
    }

    /// ВСЕ группы кэша, в которых числится штамп. Именно все: списки
    /// пересекаются, и «первая попавшаяся» врёт — `desert_stoneforests`
    /// (`generator.cfg:1932`) это ровно четыре штампа из двенадцати
    /// `desert_stones` (`:1953`), а `desert_plain_big` стоит и в рельефе, и в
    /// раскидке.
    fn groups_of(db: &PatternDb, stamp: u32) -> Vec<&str> {
        db.groups
            .iter()
            .filter(|g| g.entries.iter().any(|e| e.stamp == stamp))
            .map(|g| g.name.as_str())
            .collect()
    }

    /// Битые пустынные группы поставки приезжают ПУСТЫМИ, и это не промах
    /// нашего сборщика, а поведение оригинала (§3.8 спеки).
    ///
    /// `desert_forests_big` (`generator.cfg:2006-2078`) перечисляет 17 имён
    /// `n_desert_frt_big1…17`, а в `pattern.lib` лежат `n_desert_frt_big_1…_17`;
    /// три `desert_plateau*` (`:1808-1866`) — 11 имён `desert_plt1…11` против
    /// `desert_plt_1…_11`; группы `desert_plain_medium` в конфиге нет вовсе.
    /// У оригинала это молчаливый no-op: `_misc_SetupPatternsByType` при
    /// `pPatternList = 0` выходит сразу (`misc.script:3692-3694`), а при
    /// несуществующем имени `_misc_CheckStandPattern` возвращает `true` на
    /// пустом цикле (`:3433`, `:3474-3509`) и объектов не появляется.
    ///
    /// «Починить» их — сознательное «иначе», то есть запись
    /// `coverage/improvements.ron`, а её заводит только владелец. Тест
    /// закрепляет пустоту, чтобы починку не завели молча.
    #[test]
    fn broken_desert_groups_arrive_empty() {
        let Some(db) = real_patterns() else {
            eprintln!("skip: нет asset-cache/patterns.bin");
            return;
        };
        for name in [
            "desert_forests_big",
            "desert_plateau",
            "desert_plateau_big",
            "desert_plateau_small",
        ] {
            let g = db
                .group(name)
                .unwrap_or_else(|| panic!("нет группы {name}"));
            assert!(
                g.entries.is_empty(),
                "{name}: {} штампов, а в поставке имена битые",
                g.entries.len()
            );
        }
        assert!(
            db.group("desert_plain_medium").is_none(),
            "desert_plain_medium: в generator.cfg такой группы нет"
        );
        // А живые пустынные группы штампы приносят — иначе проверка выше
        // «проходила» бы на пустом кэше.
        for name in ["desert_stones", "desert_forests_medium", "desert_lake"] {
            let g = db
                .group(name)
                .unwrap_or_else(|| panic!("нет группы {name}"));
            assert!(!g.entries.is_empty(), "{name} пуста");
        }
    }

    /// «Побеждает ПЕРВОЕ объявление» на боевом `generator.cfg`: `desert_mng`
    /// объявлен дважды — `:156` с тремя песчаными штампами
    /// `desert_mng_1_a…_3_a` и `:1658` с летними `mng_1…mng_5`. Живёт первое
    /// (`misc.script:3573-3580`).
    #[test]
    fn desert_mine_group_is_three_sand_stamps() {
        let Some(db) = real_patterns() else {
            eprintln!("skip: нет asset-cache/patterns.bin");
            return;
        };
        for (group, prefix) in [
            ("desert_mng", "desert_mng_"),
            ("desert_mni", "desert_mni_"),
            ("desert_mnc", "desert_mnc_"),
        ] {
            let g = db.group(group).expect("пустынная группа залежей");
            assert_eq!(g.entries.len(), 3, "{group}: {} штампов", g.entries.len());
            for e in &g.entries {
                let name = &db.stamp(e.stamp).expect("штамп").name;
                assert!(name.starts_with(prefix), "{group}: {name}");
                assert!(
                    name.ends_with("_a"),
                    "{group}: {name} — это летний штамп с :1658"
                );
                assert_ne!(
                    data::patterns::mine_stamp_index(name),
                    0,
                    "{name} не попал в MINE_STAMPS"
                );
            }
        }
    }

    /// Пустынная и летняя карта на ОДНОМ сиде набраны из разных пород: в
    /// пустыне нет ни ели, ни сосны, ни берёзы, а летом нет пальм и `desert*`
    /// (§8.3). Заодно проверяется, что залежи пустыни ставятся песчаными
    /// штампами `desert_mn*_N_a`.
    #[test]
    fn desert_map_and_summer_map_share_no_species() {
        let Some(db) = real_patterns() else {
            eprintln!("skip: нет asset-cache/patterns.bin");
            return;
        };
        let map = Map::open(256, 256);
        let pts = vec![V2::new(Fx::from_num(64), Fx::from_num(64))];
        let occ = vec![true];
        let species = |nodes: &[ResourceNode]| -> std::collections::BTreeSet<String> {
            nodes
                .iter()
                .filter(|n| !n.is_deposit())
                .filter_map(|n| data::patterns::art_base(n.art))
                .map(str::to_string)
                .collect()
        };
        let summer = generate_nodes(&plan(&map, &pts, &occ, 20260905, &db));
        let desert = generate_objects(&desert_plan(&map, &pts, &occ, 20260905, &db)).nodes;
        let (sn, dn) = (species(&summer), species(&desert));
        assert!(sn.len() >= 4 && dn.len() >= 4, "{sn:?} против {dn:?}");
        assert!(
            sn.is_disjoint(&dn),
            "общие породы у лета и пустыни: {:?}",
            sn.intersection(&dn).collect::<Vec<_>>()
        );
        for n in &dn {
            assert!(
                n.contains("desert") || n.starts_with("palm"),
                "непустынная порода {n} на пустынной карте"
            );
        }
        for n in &sn {
            assert!(
                !n.contains("desert") && !n.starts_with("palm"),
                "пустынная порода {n} на летней карте"
            );
        }
        // Залежи: песчаная воронка едет ШТАМПОМ, а не перекраской.
        let mines: Vec<&ResourceNode> = desert.iter().filter(|n| n.is_deposit()).collect();
        assert!(!mines.is_empty(), "залежей на пустынной карте нет");
        for n in &mines {
            let name = data::patterns::mine_stamp_name(n.art).expect("штамп записан");
            let want = match n.kind {
                RES_GOLD => "desert_mng_",
                RES_IRON => "desert_mni_",
                _ => "desert_mnc_",
            };
            assert!(name.starts_with(want), "{name} у вида {}", n.kind);
        }
    }

    #[test]
    fn desert_lake_water_covers_every_shared_edge() {
        let Some(db) = real_patterns() else {
            eprintln!("skip: нет asset-cache/patterns.bin");
            return;
        };
        let mut total = 0;
        let mut edges = 0;
        for i in 1..=12 {
            let s = real_stamp(&db, &format!("desert_lake_{i}")).unwrap();
            let mut map = Map::open(320, 320);
            map.stand_pattern(&s, 174, 175);
            // В тесте хоста сверяем целочисленный перенос ядра с буквальным
            // округлением мировой суммы (0x75c0d7–0x75c0fc). Локальные
            // координаты из кэша могут отличаться от половины на доли ULP.
            let cx = 174.0 + (s.tiles_x() % 2) as f32 / 2.0;
            let cz = 175.0 + (s.tiles_z() % 2) as f32 / 2.0;
            let mut expected = Vec::new();
            for w in &s.waters {
                let x = Fx::from_num(cx + Fx::from_bits(w.x_bits).to_num::<f32>());
                let z = Fx::from_num(cz + Fx::from_bits(w.z_bits).to_num::<f32>());
                expected.push((x, z));
            }
            let mut actual: Vec<_> = map
                .stamp_water_fields()
                .iter()
                .map(|w| (w.x, w.z))
                .collect();
            actual.sort_unstable();
            expected.sort_unstable();
            assert_eq!(actual, expected, "{}", s.name);
            total += actual.len();
            // Дубли центров сохраняются в карте, но границу считаем один раз.
            expected.dedup();
            for &(x, z) in &expected {
                for (dx, dz) in [(Fx::ONE, Fx::ZERO), (Fx::ZERO, Fx::ONE)] {
                    if expected.binary_search(&(x + dx * 2, z + dz * 2)).is_ok() {
                        let p = V2::new(x + dx, z + dz);
                        assert!(map.water_surface_at(p).is_some(), "{} {p:?}", s.name);
                        edges += 1;
                    }
                }
            }
            if i == 2 {
                // pattern.lib:1071181–83,1071191–93, стык под водой.
                let p = V2::from_int(172, 180);
                assert!(map.water_surface_at(p).unwrap() > map.height_at(p));
            }
        }
        // Все desert_lake_1…12 (pattern.lib:1068879–1087546).
        assert_eq!(total, 729);
        assert_eq!(edges, 1220);
    }

    /// Пустынная раскладка берёт ТОЛЬКО пустынные группы: болот (`swamp_*`) и
    /// летних лесов в ней нет — они стоят в `else`-ветке
    /// (`dogenerate.inc:1899-1906`), — зато есть `desert_lake`, которого летом
    /// не бывает вовсе (`lake_big := plain*2*0`, `:1735`).
    #[test]
    fn desert_scatter_takes_only_desert_groups() {
        let Some(db) = real_patterns() else {
            eprintln!("skip: нет asset-cache/patterns.bin");
            return;
        };
        let map = Map::open(320, 320);
        let pts = vec![V2::from_int(80, 80), V2::from_int(240, 240)];
        let occ = [true, true];
        let out = generate_objects(&desert_plan(&map, &pts, &occ, 11, &db));
        assert!(
            out.stamps.len() > 20,
            "пустынных штампов {}",
            out.stamps.len()
        );
        let mut seen: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
        for s in &out.stamps {
            let gs = groups_of(&db, s.stamp);
            assert!(!gs.is_empty(), "штамп без группы");
            for g in gs {
                assert!(
                    g.starts_with("desert_"),
                    "летняя группа {g} на пустынной карте"
                );
                seen.insert(g);
            }
        }
        assert!(seen.contains("desert_lake"), "озёр в пустыне нет: {seen:?}");
        // N-K136: у seed 11 встали 15 оазисов. Счёт по Waters у соответствующих
        // имён generator.cfg:2314–2361 (pattern.lib:1068879–1087546).
        let lakes: Vec<_> = out
            .stamps
            .iter()
            .filter_map(|p| db.stamp(p.stamp)?.name.strip_prefix("desert_lake_"))
            .collect();
        assert_eq!(
            lakes,
            ["9", "12", "5", "3", "5", "10", "6", "2", "7", "7", "10", "11", "12", "6", "11"]
        );
        let mut terrain = map.clone();
        apply_stamps(&mut terrain, &db, &out.stamps);
        assert_eq!(terrain.water_field_count(), 748);
        assert_eq!(terrain.stamp_water_fields().len(), 748);
        let mut submerged = 0;
        for w in terrain.stamp_water_fields() {
            let p = V2::new(w.x, w.z);
            assert_eq!(terrain.water_surface_at(p), Some(w.y));
            if terrain.height_at(p) < w.y {
                submerged += 1;
            }
        }
        assert!(submerged > 0, "все водные поля скрыты под рельефом");
        assert!(
            seen.contains("desert_stones"),
            "камня в пустыне нет: {seen:?}"
        );
        assert!(
            seen.contains("desert_mountains"),
            "пустынного рельефа нет: {seen:?}"
        );
        // Битые группы не встают ни разу — ни одной постановки.
        for dead in [
            "desert_forests_big",
            "desert_plateau",
            "desert_plateau_big",
            "desert_plateau_small",
        ] {
            assert!(!seen.contains(dead), "{dead} что-то поставила");
        }
        // Летняя партия того же сида, наоборот, пустынного не знает.
        let summer = generate_objects(&plan(&map, &pts, &occ, 11, &db));
        for s in &summer.stamps {
            for g in groups_of(&db, s.stamp) {
                assert!(!g.starts_with("desert_"), "пустынная группа {g} летом");
            }
        }
    }

    /// Домашние блоки пустыни: порядок групп тот же, что летом, но первый
    /// блок («каменный лес» → битый `desert_forests_big`) не ставится никогда,
    /// а лес дают только блоки 3, 4 и 6, и каждый — с вероятностью 1/2
    /// (`dogenerate.inc:733-741`, `:811-820`, `:894-902`). Отсюда дерева у
    /// пустынной базы в среднем меньше, чем у летней (§8.5-8.6).
    #[test]
    fn desert_home_blocks_give_less_wood_than_summer() {
        let Some(db) = real_patterns() else {
            eprintln!("skip: нет asset-cache/patterns.bin");
            return;
        };
        let map = Map::open(128, 128);
        let pts = vec![V2::from_int(64, 64)];
        let occ = [true];
        // Группы каждого поставленного домашнего блока, по порядку блоков.
        let home = |desert: bool, seed: u64| -> (usize, Vec<Vec<String>>) {
            let p = if desert {
                desert_plan(&map, &pts, &occ, seed, &db)
            } else {
                plan(&map, &pts, &occ, seed, &db)
            };
            let mut mask = TileMask::new(128, 128);
            let mut out = MapObjects::default();
            let mut rng = Rng::new(seed);
            let mut roulette = Roulette::new(&db);
            setup_starting_resources(
                &p,
                &mut out,
                &mut mask,
                &mut rng,
                &mut roulette,
                (64.0, 64.0),
            );
            let groups = out
                .stamps
                .iter()
                .map(|s| {
                    groups_of(&db, s.stamp)
                        .into_iter()
                        .map(str::to_string)
                        .collect()
                })
                .collect();
            (
                out.nodes.iter().filter(|n| n.kind == RES_WOOD).count(),
                groups,
            )
        };
        let mut wood_d = Vec::new();
        let mut wood_s = Vec::new();
        for seed in 1..=24u64 {
            let (wd, gd) = home(true, seed);
            let (ws, gs) = home(false, seed);
            // Пустыня: только пустынные группы, битая `desert_forests_big`
            // не ставит ничего.
            for gg in &gd {
                for g in gg {
                    assert!(
                        g.starts_with("desert_"),
                        "летняя группа {g} у пустынной базы"
                    );
                    assert_ne!(g, "desert_forests_big", "битая группа что-то поставила");
                }
            }
            let stone = |gg: &Vec<String>| gg.iter().any(|g| g == "desert_stones");
            // Камень стоит дважды (блоки 2 и 5) — он у пустыни живой.
            assert_eq!(
                gd.iter().filter(|gg| stone(gg)).count(),
                2,
                "камня у пустынной базы {gd:?}"
            );
            // Лес — не больше трёх блоков из шести: первый битый, а блоки
            // 3, 4 и 6 дают его с вероятностью 1/2 каждый.
            let forest = gd.iter().filter(|gg| !stone(gg)).count();
            assert!(forest <= 3, "лесных блоков {forest}: {gd:?}");
            // Лето: «каменный лес» первым блоком, как и было.
            assert!(
                gs.first()
                    .is_some_and(|gg| gg.iter().any(|g| g == "stoneforests")),
                "{gs:?}"
            );
            wood_d.push(wd);
            wood_s.push(ws);
        }
        wood_d.sort_unstable();
        wood_s.sort_unstable();
        let med = |v: &[usize]| v[v.len() / 2];
        assert!(
            med(&wood_d) < med(&wood_s),
            "медиана дерева у базы: пустыня {} против лета {}",
            med(&wood_d),
            med(&wood_s)
        );
    }
    /// `env/env.inc/initial.inc:79-89` — ДВА независимых броска: `rnd`
    /// (`:79`) выбирает ветку, второй `random` даёт величину. Один бросок на
    /// обе роли сжимал ветку A к верхнему краю (14400…16000 вместо
    /// 8000…16000), ветку B — к 331…625; проверяем именно это.
    #[test]
    fn wood_hits_uses_two_independent_rolls() {
        let mut rng = Rng::new(20260907);
        let (mut a, mut b, mut c, mut d) = (Vec::new(), Vec::new(), 0usize, Vec::new());
        for _ in 0..20_000 {
            let h = wood_hits(&mut rng);
            if h >= 8000 {
                a.push(h);
            } else if h >= 125 {
                b.push(h);
            } else if h == 10 {
                c += 1;
            } else {
                d.push(h);
            }
        }
        // Ветка A: `floor(8000*(1+r2))`, r2 равномерно на [0,1) — весь
        // отрезок 8000…16000, а не только хвост от 14400.
        let (amin, amax) = (*a.iter().min().unwrap(), *a.iter().max().unwrap());
        assert!(amin < 8400, "ветка A прижата к верху: min = {amin}");
        assert!(amax > 15600, "ветка A не достаёт до потолка: max = {amax}");
        // Ветка B: `floor(125*(1+4*r2))` — 125…625, а не 331…625.
        let (bmin, bmax) = (*b.iter().min().unwrap(), *b.iter().max().unwrap());
        assert!(bmin < 140, "ветка B прижата к верху: min = {bmin}");
        assert!(bmax > 610, "ветка B не достаёт до потолка: max = {bmax}");
        // Ветка D: `floor(10 + rnd*(0.5 + r2*0.5)*100)` при rnd на [0.2, 0.65]
        // — целиком в 20…75.
        assert!(
            d.iter().all(|&h| (20..=75).contains(&h)),
            "ветка D вышла за 20…75: {:?}…{:?}",
            d.iter().min(),
            d.iter().max()
        );
        // Доли веток заданы порогами первого броска: 20 / 15 / 20 / 45 %.
        let n = 20_000f64;
        for (name, got, want) in [
            ("A", a.len(), 0.20),
            ("B", b.len(), 0.15),
            ("C", c, 0.20),
            ("D", d.len(), 0.45),
        ] {
            let share = got as f64 / n;
            assert!(
                (share - want).abs() < 0.02,
                "доля ветки {name}: {share} против {want}"
            );
        }
    }

    /// Ветка «10» (`:86-87`) второго броска НЕ делает: в потоке ровно один
    /// вызов на такое дерево. Проверяем счётом расхода потока — при лишнем
    /// броске 1000 деревьев съели бы больше значений.
    #[test]
    fn the_ten_hits_branch_spends_a_single_roll() {
        let mut rng = Rng::new(7);
        let mut probe = Rng::new(7);
        let mut spent = 0usize;
        for _ in 0..1000 {
            let before = spent;
            let h = wood_hits(&mut rng);
            // Догоняем контрольный поток до состояния рабочего.
            let want = if h == 10 { 1 } else { 2 };
            spent += want;
            for _ in before..spent {
                unit(&mut probe);
            }
            assert_eq!(rng, probe, "расход потока разошёлся на hits = {h}");
        }
    }
}
