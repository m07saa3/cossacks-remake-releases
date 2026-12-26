//! Вода, дно и пляж (задача П9) — клиентская сторона к ядру П8.
//!
//! Ядро (`sim::map`) отдаёт три вещи, и все три здесь и используются:
//! поле высот вершин (`Map::height_at_vertex`), гладь воды клетками 2×2 тайла
//! (`Map::is_water_field`, `Map::water_field_dims`) и смещение глади по Y
//! `cOffsetY = -0.5` (`Map::water_field_y_offset`, generatemap.inc:688).
//! У оазисов есть дополнительные поля с собственным центром и высотой.
//! Ослабление видимости дна в N-C122 — визуальная модель клиента.
//!
//! Три слоя картинки, каждый со своим источником в оригинале:
//!
//! 1. **Рельеф дна.** Земля перестала быть плоскостью: вершина меша земли
//!    садится на высоту вершины карты ([`HeightField`]). Без этого вода,
//!    лежащая на −0.5, была бы целиком под сплошной плоскостью y = 0 и не
//!    была бы видна вовсе.
//! 2. **Пляж и дно — ТЕКСТУРОЙ ЗЕМЛИ**, а не отдельным мешем: оригинал
//!    красит клетку у воды блоком `sandsea1/5/6` по направлению уклона
//!    (`texturemap.inc:415-528`, [`shore_tile`]). Полоса тегов 109/110 — это
//!    коллизионный близнец той же полосы (`misc.script:5157-5210`), и тест
//!    [`tests::sand_band_matches_shore_tags`] держит их вместе числом.
//! 3. **Гладь** — меш из водных полей с портом фрагментника
//!    оригинала `data/shaders/water/water.dev.frag` (`render/water.wgsl`).
//!    Пляжный переход суша→вода делает сам шейдер: вес глади равен
//!    `coastfade2 = clamp(глубина/1.07, 0, 1)`, цвет — `mix(дно, вода,
//!    clamp(глубина/0.57, 0, 1))`. На оставшейся доле дно постепенно
//!    скрывается под толщей воды.

use crate::GameEnt;
use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::light::NotShadowCaster;
use bevy::pbr::{Material, MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, RenderPipelineDescriptor, SpecializedMeshPipelineError,
    TextureDimension, TextureFormat,
};
use bevy::shader::ShaderRef;
use sim::map::Map;
use std::path::Path;

/// Гладь воды: маркер сущности (по нему же система понимает, что уже
/// построилась — ресурса под это заводить не нужно, сущности матча уходят
/// вместе с `GameEnt`).
#[derive(Component)]
pub struct WaterSurface;

/// `cWaterShoreHeight = -0.1` (texturemap.inc:31) — ниже этой отметки клетка
/// считается прибрежной и красится песком.
const WATER_SHORE_HEIGHT: f32 = -0.1;

/// Порог «уклон вообще есть»: `if (len>0.01)` (texturemap.inc:443).
const SLOPE_EPS: f32 = 0.01;

/// Блоки тайлов оригинала, которыми красится дно и пляж
/// (`data/terrain/tiles/tiles.lib`, текстуры `tiles/textures/<имя>.dds`).
pub const TILE_GRASS: &str = "grass1";
const TILE_SANDSEA1: &str = "sandsea1";
const TILE_SANDSEA5: &str = "sandsea5";
const TILE_SANDSEA6: &str = "sandsea6";
/// Камень на непроходимых склонах (`texturemap.inc:545-608`).
const TILE_ROCK1: &str = "rock1";
const TILE_ROCK3: &str = "rock3";
const TILE_ROCK4: &str = "rock4";
const TILE_ROCK7: &str = "rock7";
const TILE_ROCK8: &str = "rock8";

/// Пороги высоты, на которых склон перестаёт быть травой и становится камнем
/// (`texturemap.inc:592-599`): ниже `MIN` тайл не меняется вовсе, выше `MID`
/// весь склон идёт одним `rock4`, выше `HIGH` — `rock8`.
const ROCK_MIN_HEIGHT: f32 = 0.1;
const ROCK_MID_HEIGHT: f32 = 2.4;
const ROCK_HIGH_HEIGHT: f32 = 2.7;

/// Поле высот вершин карты в f32 — рабочая копия для рендера.
///
/// В ядре высоты живут в `Fx` (float в `crates/sim` запрещён), но рендеру
/// нужны они же в f32 и много раз: на каждую вершину меша земли, на каждую
/// клетку при выборе текстуры и целиком — в текстуру для шейдера воды.
pub struct HeightField {
    pub w: u32,
    pub h: u32,
    /// `(w+1) * (h+1)` значений, порядок строк сверху вниз.
    v: Vec<f32>,
}

impl HeightField {
    pub fn from_map(map: &Map) -> Self {
        let (w, h) = (map.width(), map.height());
        let mut v = Vec::with_capacity(((w + 1) * (h + 1)) as usize);
        for vy in 0..=h as i32 {
            for vx in 0..=w as i32 {
                v.push(map.height_at_vertex(vx, vy).to_num::<f32>());
            }
        }
        Self { w, h, v }
    }

    /// Высота вершины; индексы клампятся в карту — как `Map::height_at_vertex`.
    pub fn vertex(&self, x: i32, y: i32) -> f32 {
        let x = x.clamp(0, self.w as i32) as usize;
        let y = y.clamp(0, self.h as i32) as usize;
        self.v[y * (self.w as usize + 1) + x]
    }

    /// Билинейно в произвольной точке — ровно `Map::height_at`, только в f32
    /// (нужна дроблёным клеткам меша под воронками залежей).
    pub fn at(&self, x: f32, y: f32) -> f32 {
        let (vx, vy) = (x.floor(), y.floor());
        let (fx, fy) = (x - vx, y - vy);
        let (vx, vy) = (vx as i32, vy as i32);
        let top = self.vertex(vx, vy) + (self.vertex(vx + 1, vy) - self.vertex(vx, vy)) * fx;
        let bot =
            self.vertex(vx, vy + 1) + (self.vertex(vx + 1, vy + 1) - self.vertex(vx, vy + 1)) * fx;
        top + (bot - top) * fy
    }

    /// Плоская ли карта целиком (карты сценариев `Map::open` — плоские, и
    /// тогда ни воды, ни песка, ни изменения меша земли не появляется).
    pub fn is_flat(&self) -> bool {
        self.v.iter().all(|h| *h == 0.0)
    }

    /// Самая низкая и самая высокая вершина поля, тайлы. Нужна отсечению
    /// теневых caster'ов: чем ниже земля, тем дальше уходит её видимый край,
    /// и считать по нулю нельзя (кирпич N-P16, `perf-plan.md` §10.10).
    /// У сухой сценарной карты — `(0, 0)`.
    pub fn range(&self) -> (f32, f32) {
        self.v
            .iter()
            .fold((0.0f32, 0.0f32), |(lo, hi), &h| (lo.min(h), hi.max(h)))
    }

    /// Текстура высот для шейдера воды: R16Float, тексел = вершина карты.
    /// Билинейная фильтрация здесь обязана совпасть с [`Self::at`], иначе
    /// урез воды поедет относительно меша земли.
    pub fn texture(&self) -> Image {
        let mut bytes = Vec::with_capacity(self.v.len() * 2);
        for h in &self.v {
            bytes.extend_from_slice(&half::f16::from_f32(*h).to_le_bytes());
        }
        let mut img = Image::new(
            Extent3d {
                width: self.w + 1,
                height: self.h + 1,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            bytes,
            TextureFormat::R16Float,
            RenderAssetUsages::RENDER_WORLD,
        );
        img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::ClampToEdge,
            address_mode_v: ImageAddressMode::ClampToEdge,
            mag_filter: ImageFilterMode::Linear,
            min_filter: ImageFilterMode::Linear,
            ..default()
        });
        img
    }
}

/// Блок текстуры клетки `(x, y)` — правило оригинала `texturemap.inc:415-528`.
///
/// Дословно: высота берётся у ВЕРШИНЫ клетки, четыре соседние вершины дают
/// вектор уклона `(lh-rh, th-bh)`; при длине `> 0.01` его угол делится на
/// восемь секторов по 45°, повёрнутых на 180°, и каждому сектору назначен
/// свой блок песка. Клетка без уклона (ровное дно глубокой воды) остаётся
/// травой — это тоже оригинал, а не упрощение.
///
/// **Условие «маска.b > 0 и height < cWaterShoreHeight» сведено к одному
/// сравнению.** У оригинала песок кладётся, когда синий канал маски ненулевой
/// И высота ниже −0.1. Маски у клиента нет, но она и не нужна: высота вершины
/// равна `-1.1·b/255` (`height_from_mask`), а прибрежное сглаживание трогает
/// только вершины НИЖЕ −0.01 (`smooth_vertex`), то есть сухая вершина `b = 0`
/// навсегда остаётся на нуле. Значит `height < -0.1` уже влечёт `b > 0`.
pub fn shore_tile(hf: &HeightField, x: i32, y: i32) -> &'static str {
    let height = hf.vertex(x, y);
    if height >= WATER_SHORE_HEIGHT {
        return TILE_GRASS;
    }
    let dir_x = hf.vertex(x - 1, y) - hf.vertex(x + 1, y);
    let dir_y = hf.vertex(x, y - 1) - hf.vertex(x, y + 1);
    let len = (dir_x * dir_x + dir_y * dir_y).sqrt();
    if len <= SLOPE_EPS {
        return TILE_GRASS;
    }
    // `VectorAngle(1,0,0, dirX,0,dirY)` — угол в градусах [0, 180], знак
    // задаётся отдельной строкой `if (dirY<0) then vecangle := -vecangle`.
    let mut angle = (dir_x / len).clamp(-1.0, 1.0).acos().to_degrees();
    if dir_y < 0.0 {
        angle = -angle;
    }
    angle += 180.0;
    // Восемь секторов подряд, как в скрипте: R, RB, B, LB, L, LT, T и всё
    // остальное — RT. Хвост [337.5, 360] у оригинала попадает в RT, а не в R
    // (цепочка `if/else if` заканчивается безусловным `bRT := True`) —
    // переносим как есть.
    let sector = ((angle + 22.5) / 45.0).floor() as i32;
    match sector {
        0 => TILE_SANDSEA6, // bR
        1 => TILE_SANDSEA6, // bRB
        2 => TILE_SANDSEA1, // bB
        3 => TILE_SANDSEA5, // bLB
        4 => TILE_SANDSEA6, // bL
        5 => TILE_SANDSEA6, // bLT
        6 => TILE_SANDSEA1, // bT
        _ => TILE_SANDSEA5, // bRT
    }
}

/// Блок КАМНЯ для клетки `(x, y)` — вторая ветка того же правила
/// (`texturemap.inc:557-608`), `None` — клетка остаётся травой.
///
/// Оригинал заходит сюда, когда клетка не прибрежная (первая ветка) и при
/// этом «край карты ИЛИ в ней есть тег коллизии»
/// (`GetMapCollisionTagInRadius(x, y, 0, False) > 0`). Тег на этот момент
/// бывает только рельефный или водный: текстурирование идёт ДО расстановки
/// зданий. У нас земля печётся уже с домами на карте, поэтому вызывающий
/// подаёт сюда именно рельефный тег ([`sim::map::TAG_TERRAIN`], уклон круче
/// `slope_axis`), а не «любой ненулевой» — иначе камень полез бы из-под
/// стартовых построек.
///
/// Нарезка секторов у камня СВОЯ, не такая, как у песка, и разворота на 180°
/// здесь нет: цепочка `if/else if` переносится дословно, вместе с
/// перекрытиями диапазонов (`[22.5, 67.5]` проверяется раньше, чем
/// `[-45, 45]`, поэтому угол 30° — это «правый нижний», а не «правый»).
pub fn rock_tile(hf: &HeightField, x: i32, y: i32) -> Option<&'static str> {
    let height = hf.vertex(x, y);
    let dir_x = hf.vertex(x - 1, y) - hf.vertex(x + 1, y);
    let dir_y = hf.vertex(x, y - 1) - hf.vertex(x, y + 1);
    let len = (dir_x * dir_x + dir_y * dir_y).sqrt();
    if len <= SLOPE_EPS {
        return None;
    }
    let mut angle = (dir_x / len).clamp(-1.0, 1.0).acos().to_degrees();
    if dir_y < 0.0 {
        angle = -angle;
    }
    // Порядок веток — оригинала (`:560-575`), назначения блоков — `:577-591`.
    let by_sector = if (22.5..=67.5).contains(&angle) {
        TILE_ROCK4 // bRB
    } else if (120.0..=170.0).contains(&angle) {
        TILE_ROCK7 // bLB
    } else if (-45.0..=45.0).contains(&angle) {
        TILE_ROCK4 // bR
    } else if (45.0..=135.0).contains(&angle) {
        TILE_ROCK1 // bB
    } else if (-135.0..=-45.0).contains(&angle) {
        TILE_ROCK4 // bT
    } else {
        TILE_ROCK3 // bL
    };
    let abs = height.abs();
    if abs > ROCK_HIGH_HEIGHT {
        Some(TILE_ROCK8)
    } else if abs > ROCK_MID_HEIGHT {
        Some(TILE_ROCK4)
    } else if abs < ROCK_MIN_HEIGHT {
        // Почти на уровне моря склон камнем не красится (`:598-599`).
        None
    } else {
        Some(by_sector)
    }
}

/// Материал глади: порт `data/shaders/water/water.dev.frag`.
///
/// Из шести файлов `data/shaders/water/` подключены ровно два — `water.dev.*`
/// (`water.lib:67-68`), остальные четыре сироты (`shaders-catalog.md` §7).
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct WaterMaterial {
    /// Высоты вершин карты (R16Float) — `hmapTex` оригинала.
    #[texture(0)]
    #[sampler(1)]
    pub hmap: Handle<Image>,
    /// `waveMap` — `data/water/textures/diffusewaves2.bmp`
    /// (`water.lib:43`, `NormalMapLibMaterialName = DiffuseWaves2`).
    #[texture(2)]
    #[sampler(3)]
    pub wave: Handle<Image>,
    /// x/y — карта в тайлах, z — резерв, w — гейн кадра.
    #[uniform(4)]
    pub params: Vec4,
    /// xyz — подстановка отражения, w — глубина при чисто синей маске.
    #[uniform(5)]
    pub reflection: Vec4,
    /// `ShadowBlendingDiffuse` палитры сезона в rgb, w — запас: лето
    /// `140,140,140` (`colors.lib:33`), зима `180,180,200` (`:96`). Вода
    /// берёт из него ОДИН канал и множит на 0.7 (`water.dev.frag:140`).
    #[uniform(6)]
    pub shadow_tint: Vec4,
}

impl Material for WaterMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://cossacks_remake/render/water.wgsl".into()
    }
    /// Шейдер уже взвесил гладь и толщу воды. Блендер добавляет только
    /// просвечивающую долю дна. Над урезом нулевой RGBA сохраняет сушу.
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Premultiplied
    }
    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // Гладь видна и снизу (камера может уйти под уровень воды у обрыва),
        // а стоит она ноль: один квад на поле 2×2 тайла.
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// Гейн кадра: множитель, которым шейдер воды переводит свой результат из
/// 8-битного кадра ОРИГИНАЛА в наш кадр. Применяется в ГАММЕ и вместе с
/// вычитанием подъёма чёрного (`TONE_LIFT` в `water.wgsl`) СНИМАЕТ с воды
/// тон-ядро, которое экранный проход `render/tone.wgsl` наложит на весь кадр.
///
/// **Почему воде тон снимается, а земле нет.** Земля отдаёт до-тоновую
/// величину по построению: `hf.pvl.smx9.frag` пишет `tex·(ambient+diffuse)`
/// в кадр, тон приходит потом. У воды же свободная константа [`REFLECTION`]
/// подогнана по кадру оригинала `_p9.orig.sea2.png`, который через тон УЖЕ
/// прошёл, — значит `rescolor` у нас величина ПОСТ-тоновая, и без обратной
/// подстановки тон лёг бы на воду вторым слоем. Замер круга 2 кирпича
/// N-C17b-1 (сцена `game.water`, регион `400,440,400,160`): с тон-ядром и
/// прежним гейном 1.08 вода давала люму 146.2 при клиппинге (max 255) против
/// 94.4 без кирпича, а отношение «вода/песок» уезжало с 0.672 на 1.021.
///
/// **Разложение числа.** `0.438 = (1/1.48066)·0.6486`, где
/// `1.48066 = hdrIntencity·(1 + blurOpacity)·contrast = 1.5·1.0390625·0.95`
/// (`posteffects.lib:21, 20, 12`; у нас `render/tone.wgsl:56-58, 62`) — гейн
/// тон-ядра, а `0.6486` — остаток шкалы между нашим кадром и кадром
/// оригинала, тот самый свободный «перевод шкалы», которым эта константа была
/// и раньше (была 1.08 в линейных единицах). Остаток подогнан ЗАМЕРОМ по
/// внутрикадровому отношению, не на глаз. Чистая обратная подстановка
/// (гейн 0.675374) даёт воде люму 104.8 — столько же, сколько записано у
/// сцены ДО тон-ядра (`reference/scenes.json`, «яркость 104.8»), то есть тон
/// она снимает ровно; но песок у нас с тех пор поярчал до 136.8/108.5, и
/// отношения вышли бы 0.766 и 0.966 при допуске 0.62..0.80. Ход подгонки —
/// три снятых сборки: 0.675374 → 104.8 (по двум замерам, `REFLECTION = 0` →
/// 97.2 и `REFLECTION·0.72` → 101.1, вклад квадратичен по цвету),
/// 0.545 → 93.7, 0.438 → 85.4 (отношения 0.632 и 0.789, оба внутри допуска).
///
/// ДОЛГ: остаток 0.6486 — подгонка, а не число оригинала. Невязка сидит в
/// шейдере ВОДЫ, а не в свете: с П9 наша вода ярче песка, чем у оригинала —
/// отношение вода/песок 0.82 против 0.672 по тем же окнам, — и остаток гасит
/// ровно её: в люме кадра он даёт множитель 0.815 (104.8 → 85.4), а
/// `0.82·0.815 = 0.668`, то есть отношение оригинала. Снимет долг честный
/// проход отражения (см. [`REFLECTION`]) либо перевывод цвета воды, а НЕ
/// вопрос о свете: `GROUND_LIGHT_GAP` работает в другую сторону
/// (`render/ground.wgsl:97` — земля свет НЕДОБИРАЕТ), а сравнение «наш песок
/// 136.8 против 122.8 у оригинала» межкадровое, что `_note` сцены
/// `game.water` прямо запрещает как довод.
const FRAME_GAIN: f32 = 0.438;

/// Подстановка `reflectionMap`: у нас нет прохода зеркального отражения
/// сцены, а слагаемое `refcol` в оригинале даёт воде почти весь её тон
/// (`water.dev.frag:207-213`). Ставим сюда постоянный цвет отражения и
/// прогоняем его через ту же формулу `refcol *= (r+g+b)`.
///
/// **Величина подобрана замером кадра оригинала, а не на глаз.** Эталон —
/// вода на карте «Острова» (кадр `asset-cache/reference/_p9.orig.sea2.png`,
/// область `1080,480,110,35`): среднее `(76.1, 84.6, 79.8)`, яркость 82.5,
/// B/G 0.943, R/G 0.899. Первая проба `(0.20, 0.25, 0.30)` давала у нас
/// `(100, 120, 115)` — светлее эталона в 1.45 раза по яркости; `refcol`
/// квадратичен по этому цвету, поэтому множитель 0.55 по цвету даёт 0.3 по
/// вкладу.
///
/// **Пересчёт круга 2 (N-C17b-1) число не сдвинул, и вот почему.** Сколько
/// тона держит эта подстановка У НАС — замерено сборкой с `REFLECTION = 0`
/// против штатной (сцена `game.water`, регион `400,440,400,160`, гейн
/// 0.675374): `(90.0, 101.1, 79.6)` против `(96.0, 108.8, 91.7)`, то есть
/// вклад `(6.0, 7.7, 12.1)` байта из 90/101/80 — 8 % люмы. Тон воды у нас
/// держат не отражение, а `WATERCOLOR2`, множитель `2.2 + watershade` и
/// блики; поэтому весь пересчёт лёг в [`FRAME_GAIN`], а цвет отражения
/// остался тем, каким его подогнали по кадру.
///
/// **И потому совпадение тона НИЧЕГО не доказывает про верность порта.**
/// Константа — свободный параметр, подогнанный под то самое пятно, которым
/// потом тон и подтверждается: любую ошибку остальных слагаемых она частично
/// съест, а разойтись с эталоном ей просто нечем. Верность переноса держат
/// другие вещи (константы §8 `shaders-catalog.md`, формулы `water_map`,
/// `nautic`, `particles`, порядок умножения), а приёмка тона — критерий
/// ВНУТРИ одного кадра, а не абсолютное число: отношение яркостей вода/песок,
/// см. запись `client.water-render` в `coverage/behavior.ron`.
///
/// ДОЛГ: честное отражение — отдельный проход рендера; пока его нет, эта
/// константа остаётся подстановкой, а не перенесённым числом оригинала.
/// N-C122: прежние замеры выше относятся к глади без ослабления дна.
/// Контроль цвета по глубине см. в `docs/port/bricks/N-C122.md`.
const REFLECTION: Vec3 = Vec3::new(0.11, 0.13, 0.15);

/// Номинальная толща воды без волны и рельефа (generatemap.inc:7,567,688).
fn basin_depth() -> f32 {
    (sim::map::water_field_y_offset() - sim::map::mask_water_height()).to_num()
}

/// Для миникарты и маркеров учитываем и регулярные поля, и воду штампа.
pub fn water_level_at(map: &Map, x: f32, z: f32) -> Option<f32> {
    let point = sim::V2::new(sim::Fx::checked_from_num(x)?, sim::Fx::checked_from_num(z)?);
    map.water_surface_at(point).map(|y| y.to_num())
}

/// Меш глади: по квадрату на водное поле 2×2 тайла, на высоте самого поля.
///
/// Поля берутся у ядра как есть, вместе с ошибкой на единицу оригинала
/// (пятно глади шире воды на одно поле, `m4-water.md` §2 п. 1): лишний
/// периметр всё равно гасит шейдер — там высота дна выше уровня воды.
pub fn water_mesh(map: &Map) -> Option<Mesh> {
    let (fw, fh) = map.water_field_dims();
    let size = sim::map::WATER_FIELD_SIZE as f32;
    let y = sim::map::water_field_y_offset().to_num::<f32>();
    let bounds = Vec2::new(map.width() as f32, map.height() as f32);
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut quad = |origin: Vec2, level: f32| {
        let [x0, z0] = origin.max(Vec2::ZERO).to_array();
        let [x1, z1] = (origin + Vec2::splat(size)).min(bounds).to_array();
        if x1 <= x0 || z1 <= z0 {
            return;
        }
        let base = positions.len() as u32;
        for (px, pz) in [(x0, z0), (x1, z0), (x1, z1), (x0, z1)] {
            positions.push([px, level, pz]);
            normals.push([0.0, 1.0, 0.0]);
            uvs.push([px / bounds.x, pz / bounds.y]);
        }
        indices.extend_from_slice(&[base, base + 3, base + 2, base, base + 2, base + 1]);
    };
    for fy in 0..fh {
        for fx in 0..fw {
            if map.is_water_field(fx, fy) {
                quad(Vec2::new(fx as f32, fy as f32) * size, y);
            }
        }
    }
    // Поля штампа могут начинаться между узлами регулярной сетки.
    for f in map.stamp_water_fields() {
        let center = Vec2::new(f.x.to_num(), f.z.to_num());
        quad(center - Vec2::splat(size * 0.5), f.y.to_num());
    }
    if indices.is_empty() {
        return None;
    }
    let mut mesh = Mesh::new(
        bevy::mesh::PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(bevy::mesh::Indices::U32(indices));
    Some(mesh)
}

/// Текстура волн `diffusewaves2.bmp` (512×512, 24 bpp) — та, что называет
/// `water.lib:43`. Формат в игре `tfLuminance`, `TextureWrap = twBoth`,
/// фильтр линейный: берём красный канал в R8Unorm с повтором по обеим осям.
fn load_wave_texture(images: &mut Assets<Image>, dir: Option<&Path>) -> Handle<Image> {
    let decoded = dir.and_then(|dir| {
        let path = dir
            .join("data")
            .join("water")
            .join("textures")
            .join("diffusewaves2.bmp");
        let bytes = std::fs::read(&path)
            .map_err(|e| warn!("волны {} не читаются: {e}", path.display()))
            .ok()?;
        importer::bmp::decode_bmp(&bytes)
            .map_err(|e| warn!("волны {} не разбираются: {e}", path.display()))
            .ok()
    });
    let (w, h, data) = match decoded {
        Some(img) => {
            let data = img.rgba.chunks_exact(4).map(|p| p[0]).collect::<Vec<u8>>();
            (img.width, img.height, data)
        }
        // Без копии игры волн взять негде — кладём хеш-шум того же смысла
        // (`noise1` оригинала, water.dev.frag:51-63, оставленный там без дела).
        None => {
            const N: u32 = 64;
            let mut data = Vec::with_capacity((N * N) as usize);
            for i in 0..N * N {
                let x = (i as f32 * 12.9898).sin() * 43758.545;
                data.push(((x - x.floor()) * 255.0) as u8);
            }
            (N, N, data)
        }
    };
    let mut img = Image::new(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::R8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    images.add(img)
}

/// Поставить гладь воды. Зовётся один раз на матч из `scene::setup_field`
/// (там же, где земля: карта приезжает со снапшотом и больше не меняется).
#[allow(clippy::too_many_arguments)] // сезон карты плюс три хранилища Bevy
pub fn spawn_water(
    commands: &mut Commands,
    map: &Map,
    hf: &HeightField,
    game_dir: Option<&Path>,
    winter: bool,
    images: &mut Assets<Image>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<WaterMaterial>,
) {
    let Some(mesh) = water_mesh(map) else {
        return;
    };
    let hmap = images.add(hf.texture());
    let wave = load_wave_texture(images, game_dir);
    let material = materials.add(WaterMaterial {
        hmap,
        wave,
        params: Vec4::new(map.width() as f32, map.height() as f32, 0.0, FRAME_GAIN),
        reflection: REFLECTION.extend(basin_depth()),
        shadow_tint: crate::render::shadow_tint(winter),
    });
    commands.spawn((
        GameEnt,
        WaterSurface,
        Mesh3d(meshes.add(mesh)),
        MeshMaterial3d(material),
        Transform::IDENTITY,
        // Гладь не отбрасывает тень: в оригинале вода тень ПРИНИМАЕТ
        // (`ShadowMapEnable = True`, water.lib:61), но не бросает.
        NotShadowCaster,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::map::{Layer, HALF_PER_TILE, TAG_WATERBORDER};

    /// Карта с квадратным озером: синий канал маски 255 внутри, 0 снаружи.
    fn lake_map(side: u32, lake: std::ops::Range<u32>) -> Map {
        let mut blue = vec![0u8; (side * side) as usize];
        for y in lake.clone() {
            for x in lake.clone() {
                blue[(y * side + x) as usize] = 255;
            }
        }
        let mask = sim::map::HeightMask::new(side, side, blue);
        let mut m = Map::open(side, side);
        m.generate_terrain(&mask);
        m
    }

    /// Гладь обычного озера лежит РОВНО на `cOffsetY = -0.5`.
    #[test]
    fn water_mesh_sits_at_the_core_offset() {
        let m = lake_map(32, 8..24);
        let mesh = water_mesh(&m).expect("озеро даёт гладь");
        let bevy::mesh::VertexAttributeValues::Float32x3(pos) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap()
        else {
            panic!("позиции не Float32x3");
        };
        assert!(pos.iter().all(|p| p[1] == -0.5), "гладь не на -0.5");
        // Квадратов ровно столько, сколько водных полей у ядра.
        assert_eq!(pos.len(), m.water_field_count() * 4);
        // Сухая карта глади не даёт вовсе.
        assert!(water_mesh(&Map::open(16, 16)).is_none());
    }

    #[test]
    fn oasis_water_mesh_keeps_local_height_and_half_tile_offset() {
        let stamp = data::patterns::Stamp {
            width: 4,
            height: 3,
            waters: vec![data::patterns::StampWater {
                x_bits: 0,
                y_bits: sim::Fx::from_num(-0.75).to_bits(),
                z_bits: 0,
            }],
            ..default()
        };
        let mut map = Map::open(16, 16);
        map.set_height(5, 4, sim::Fx::from_num(0.5));
        map.stand_pattern(&stamp, 5, 4);
        map.stand_pattern(&stamp, 0, 0);
        let mesh = water_mesh(&map).unwrap();
        let bevy::mesh::VertexAttributeValues::Float32x3(pos) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap()
        else {
            panic!("ожидались координаты вершин");
        };
        assert_eq!(pos.len(), 8);
        // Поле у края обрезано, второе получило высоту опоры и не выровнено по сетке.
        assert_eq!(pos[0], [0., -0.75, 0.]);
        assert_eq!(pos[2], [1.5, -0.75, 1.]);
        assert_eq!(pos[4], [4.5, -0.25, 3.]);
        assert_eq!(pos[6], [6.5, -0.25, 5.]);
        assert_eq!(water_level_at(&map, 5.5, 4.), Some(-0.25));
        assert_eq!(water_level_at(&map, 6.5, 4.), None);
        let mut mixed = lake_map(32, 12..24);
        mixed.stand_pattern(&stamp, 3, 3);
        assert_eq!(
            water_mesh(&mixed).unwrap().count_vertices(),
            mixed.water_field_count() * 4
        );
        assert_eq!(water_level_at(&mixed, 16., 16.), Some(-0.5));
    }

    #[test]
    fn water_column_matches_blue_mask_and_uses_premultiplied_blending() {
        let bottom = sim::map::height_from_mask(0, 255, sim::map::MaskTerrain::None);
        let column = sim::map::water_field_y_offset() - bottom;
        assert_eq!(basin_depth(), 0.6);
        assert_eq!(column.to_num::<f32>(), basin_depth());
        let material = WaterMaterial {
            hmap: default(),
            wave: default(),
            params: Vec4::ZERO,
            reflection: REFLECTION.extend(basin_depth()),
            shadow_tint: crate::render::shadow_tint(false),
        };
        assert_eq!(material.alpha_mode(), AlphaMode::Premultiplied);
        let src = include_str!("water.wgsl");
        assert!(src.contains("srgb_to_linear(pre_tone) * coastfade2 * tint + scatter * volume"));
        assert!(src.contains("vec4<f32>(radiance, coastfade2 + volume)"));
    }

    /// Текстура в рендере — канал R выбранного BMP в линейной шкале.
    #[test]
    fn water_wave_texture_has_the_expected_mean() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let mut images = Assets::<Image>::default();
        let wave = load_wave_texture(&mut images, Some(&dir));
        let texture = images.get(&wave).unwrap();
        assert_eq!(texture.texture_descriptor.format, TextureFormat::R8Unorm);
        let samples = texture.data.as_ref().unwrap();
        assert_eq!(samples.len(), 512 * 512);
        let mean =
            samples.iter().map(|&v| f64::from(v)).sum::<f64>() / (255.0 * samples.len() as f64);
        assert!((mean - 0.7796).abs() < 0.0001, "{mean}");
    }

    /// Песок накрывает МОКРУЮ сторону полосы берега (тег 110).
    ///
    /// Два правила оригинала считаются в разных местах и накрывают разное:
    /// текстурное (`texturemap.inc:463-528`) кладёт песок на ВЕСЬ подводный
    /// склон (`height < -0.1` при ненулевом уклоне), а коллизионное
    /// (`misc.script:5157-5210`) красит полосу шириной 3 полуклетки по обе
    /// стороны уреза. Значит песка законно больше, чем полосы; проверяемое
    /// утверждение — что полоса 110 (вода у берега) лежит внутри песка.
    ///
    /// Замер на озере 24×24 в карте 48×48: песка 542 тайла, из них внутри
    /// полосы 109/110 — 201; в обратную сторону тайлов с тегом 110 — 166, и
    /// песком покрыты 164 из них (98.8 %).
    ///
    /// Числа закреплены РАВЕНСТВОМ, а не порогом: карта здесь построена руками
    /// и детерминирована целиком, поэтому «≥ 90 %» ничего бы не защищало —
    /// уехать могло бы и до 90 % молча. Сдвинулось число — сдвинулось либо
    /// правило текстур, либо разметка тегов в ядре, и это надо увидеть.
    #[test]
    fn sand_band_matches_shore_tags() {
        let m = lake_map(48, 12..36);
        let hf = HeightField::from_map(&m);
        let (mut sand, mut border, mut border_sand) = (0u32, 0u32, 0u32);
        for y in 0..m.height() as i32 {
            for x in 0..m.width() as i32 {
                let is_sand = shore_tile(&hf, x, y) != TILE_GRASS;
                sand += u32::from(is_sand);
                // Мокрая сторона полосы берега: тег 110 хоть в одной из
                // четырёх полуклеток тайла.
                let wet = [(0, 0), (1, 0), (0, 1), (1, 1)].iter().any(|(dx, dz)| {
                    m.tag(x * HALF_PER_TILE + dx, y * HALF_PER_TILE + dz, Layer::Units)
                        == TAG_WATERBORDER
                });
                if wet {
                    border += 1;
                    border_sand += u32::from(is_sand);
                }
            }
        }
        assert_eq!(
            (sand, border, border_sand),
            (542, 166, 164),
            "песок/полоса 110/пересечение разошлись с замером док-строки"
        );
        // А песка больше полосы — он идёт до дна (см. док-строку теста).
        assert!(sand > border);
    }

    /// Сухая и плоская карта сценариев ничего не меняет: ни песка, ни воды,
    /// ни рельефа в меше земли.
    #[test]
    fn flat_map_stays_grass() {
        let m = Map::open(16, 16);
        let hf = HeightField::from_map(&m);
        assert!(hf.is_flat());
        for y in 0..16 {
            for x in 0..16 {
                assert_eq!(shore_tile(&hf, x, y), TILE_GRASS);
            }
        }
    }

    /// Секторы блоков песка — те же восемь ветвей, что у оригинала.
    /// Уклон задаём руками: «вода слева» → dirX = lh-rh < 0 → угол 180 → +180
    /// = 360 → хвостовая ветка RT (`sandsea5`).
    #[test]
    fn shore_tile_sectors_follow_the_script() {
        let mut hf = HeightField {
            w: 4,
            h: 4,
            v: vec![0.0; 25],
        };
        let set = |hf: &mut HeightField, x: i32, y: i32, h: f32| {
            hf.v[(y * 5 + x) as usize] = h;
        };
        // Клетка (2,2) под водой, слева глубже — уклон вниз-влево.
        set(&mut hf, 2, 2, -0.5);
        set(&mut hf, 1, 2, -1.0);
        set(&mut hf, 3, 2, 0.0);
        assert_eq!(shore_tile(&hf, 2, 2), TILE_SANDSEA5);
        // Зеркально: глубже справа → dirX > 0 → угол 0 → +180 = 180 → bL.
        set(&mut hf, 1, 2, 0.0);
        set(&mut hf, 3, 2, -1.0);
        assert_eq!(shore_tile(&hf, 2, 2), TILE_SANDSEA6);
        // Ровное дно текстуру не меняет (порог len > 0.01).
        set(&mut hf, 1, 2, -0.5);
        set(&mut hf, 3, 2, -0.5);
        assert_eq!(shore_tile(&hf, 2, 2), TILE_GRASS);
        // Мелководье выше -0.1 песком не красится.
        set(&mut hf, 2, 2, -0.05);
        set(&mut hf, 1, 2, -1.0);
        assert_eq!(shore_tile(&hf, 2, 2), TILE_GRASS);
    }

    /// Камень на склоне: пороги высоты и секторы — из `texturemap.inc`.
    ///
    /// Уклон задаётся руками, как в тесте песка. Высота вершины здесь ВЫШЕ
    /// уровня моря, поэтому ветка песка не при чём — клетку красит только
    /// правило камня.
    #[test]
    fn rock_tile_follows_the_script() {
        let mut hf = HeightField {
            w: 4,
            h: 4,
            v: vec![0.0; 25],
        };
        let set = |hf: &mut HeightField, x: i32, y: i32, h: f32| {
            hf.v[(y * 5 + x) as usize] = h;
        };
        // Слева выше -> dirX = lh-rh > 0 -> угол 0 -> ветка bR: `rock4`.
        set(&mut hf, 2, 2, 1.0);
        set(&mut hf, 1, 2, 2.0);
        set(&mut hf, 3, 2, 0.0);
        assert_eq!(rock_tile(&hf, 2, 2), Some(TILE_ROCK4));
        // Сверху выше -> dirY > 0 -> угол +90 -> ветка bB: `rock1`.
        set(&mut hf, 1, 2, 1.0);
        set(&mut hf, 3, 2, 1.0);
        set(&mut hf, 2, 1, 2.0);
        set(&mut hf, 2, 3, 0.0);
        assert_eq!(rock_tile(&hf, 2, 2), Some(TILE_ROCK1));
        // Снизу выше -> угол -90 -> ветка bT: снова `rock4`.
        set(&mut hf, 2, 1, 0.0);
        set(&mut hf, 2, 3, 2.0);
        assert_eq!(rock_tile(&hf, 2, 2), Some(TILE_ROCK4));
        // Высокий склон: |h| > 2.4 — весь `rock4`, |h| > 2.7 — `rock8`.
        set(&mut hf, 2, 2, 2.5);
        assert_eq!(rock_tile(&hf, 2, 2), Some(TILE_ROCK4));
        set(&mut hf, 2, 2, 2.8);
        assert_eq!(rock_tile(&hf, 2, 2), Some(TILE_ROCK8));
        // Почти на уровне моря склон камнем не красится вовсе.
        set(&mut hf, 2, 2, 0.05);
        assert_eq!(rock_tile(&hf, 2, 2), None);
        // Ровное место — тоже ничего (порог len > 0.01).
        set(&mut hf, 2, 2, 1.0);
        set(&mut hf, 2, 1, 1.0);
        set(&mut hf, 2, 3, 1.0);
        assert_eq!(rock_tile(&hf, 2, 2), None);
    }

    /// Билинейная выборка совпадает с ядром (`Map::height_at`) — иначе меш
    /// земли и текстура высот для шейдера разъедутся по урезу воды.
    #[test]
    fn bilinear_matches_the_core() {
        let m = lake_map(24, 6..18);
        let hf = HeightField::from_map(&m);
        for (x, y) in [(5.5, 5.5), (11.25, 12.75), (0.0, 0.0), (23.5, 6.5)] {
            let core = m
                .height_at(sim::V2::new(sim::Fx::from_num(x), sim::Fx::from_num(y)))
                .to_num::<f32>();
            assert!(
                (hf.at(x, y) - core).abs() < 1e-4,
                "({x}, {y}): {} против {core}",
                hf.at(x, y)
            );
        }
    }
}
