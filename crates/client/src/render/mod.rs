//! Крауд-рендер VAT (веха M3, агент B; решение — ADR-0010).
//!
//! Один класс юнита = один меш + один [`VatMaterial`] + N сущностей
//! `(Mesh3d, MeshMaterial3d, MeshTag(слот), Transform, Aabb)` — батчинг
//! Bevy сам собирает их в один multidraw. Пер-инстанс данные (цикл, фаза,
//! цвет игрока) лежат в storage-буфере материала и перезаливаются каждый кадр
//! ([`upload_instances`]); слоты выдаёт [`ClassBatch`].
//!
//! Слои: `client::vat` печёт байты текстур (чисто, кэшируется), здесь —
//! только сборка GPU-ассетов и жизненный цикл батчей. Класс, у которого не
//! нашлось модели/текстуры, помечается [`ClassVisual::Failed`] — scene
//! рисует его старым диском; падать из-за ассетов клиенту нельзя.
//!
//! Тени: юниты и трупы — честные shadow caster'ы солнца (scene.rs включает
//! shadow map у DirectionalLight). Теневой вершинник `vat_prepass.wgsl`
//! повторяет VAT-деформацию, доступ материала к биндингам в shadow-проходе
//! открывает `alpha_mode = Mask` (подробности у [`Material::alpha_mode`]
//! ниже). Чужую тень юнит ПРИНИМАЕТ — как в оригинале, девятью тапами с
//! шагом `1/shadowSize` и бинарным порогом 0.999 (`object_shadow` в
//! `vat.wgsl` и `team_tint.wgsl`, `docs/spec/shadow-9tap.md` §3, §8).

pub(crate) mod naval;
/// Вода, дно и пляж (задача П9): материал глади, поле высот и правило
/// песчаных тайлов. Живёт здесь, потому что это рендер террейна, а не логика.
pub mod water;
pub(crate) mod wheels;

/// Тон-ядро оригинала экранным проходом (кирпич N-C17b-1): filter → gauss ×5
/// → tonecont. Свой плагин, потому что это проход рендер-графа, а не материал.
pub mod tone;

use crate::game::{Game, NetRes};
use bevy::asset::{embedded_asset, RenderAssetUsages};
use bevy::camera::primitives::Aabb;
use bevy::image::{CompressedImageFormats, ImageSampler, ImageType};
use bevy::mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{
    ExtendedMaterial, Material, MaterialExtension, MaterialPipeline, MaterialPipelineKey,
    MaterialPlugin, MeshPipelineKey,
};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, DepthBiasState, Extent3d, Face, FrontFace, RenderPipelineDescriptor, ShaderType,
    SpecializedMeshPipelineError, TextureDimension, TextureFormat,
};
use bevy::render::renderer::RenderDevice;
use bevy::render::storage::ShaderBuffer;
use bevy::shader::{ShaderDefVal, ShaderRef};
use bevy::tasks::{block_on, poll_once, AsyncComputeTaskPool, Task};
use client::logic::anim::wreck;
use client::logic::anim::{resolve_cycles, walk_factors, WALK_FACTOR_DEFAULT};
use client::logic::playercolor;
use client::vat;
use std::sync::Arc;

/// Имя шейдер-дефа, которым сторона карты теней уезжает в шейдеры объектов.
///
/// В юниформах Bevy размера карты НЕТ: `Lights` его не содержит, а
/// `DirectionalCascade` даёт только `texel_size` в МИРОВЫХ единицах
/// (`bevy_pbr-0.19.0/src/render/mesh_view_types.wgsl:27-31`). Единственный
/// источник числа у нас — [`crate::perfprobe::shadow_map_size`].
const SHADOW_MAP_SIZE_DEF: &str = "CR_SHADOW_MAP_SIZE";

/// Шаг девяти тапов тени у ОБЪЕКТОВ — один тексель карты теней
/// (`float of = 1.0/shadowSize`, `data/shaders/obj/unit.smx9.id8.frag:50`,
/// `build.ppl.smx9.id7.frag:29`).
///
/// Константой в `.wgsl` это число писать нельзя: `CR_SHADOW_MAP` меняет
/// сторону карты на запуске (`perfprobe::shadow_map_size`, умолчание 2048), и
/// шаг обязан ехать за ней — в этом и состоит `1/shadowSize` оригинала. У
/// ЗЕМЛИ механизм другой: там жёсткий `1/512` (`hf.pvl.smx9.frag:22`) и
/// юниформ `shadowSize` классу вообще не привязан (`shaders.lib:930`), поэтому
/// `ground.wgsl` этот деф не использует (`docs/spec/shadow-9tap.md` §4).
///
/// Ноль (`CR_SHADOW_MAP=0` — тени выключены) поднимается до 1: делить на ноль
/// в константном выражении WGSL нельзя, а сама тень при выключенной карте не
/// считается — `DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT` снят.
///
/// Умолчание — 2048: столько в дефолтном профиле игры и в её пресете High
/// (`config.res:374`, `:47`), решение владельца 2026-09-05 (кирпич N-C75).
///
/// ОГОВОРКА, которую надо помнить при сверке с эталонными кадрами: на машине,
/// с которой они сняты, в профиле стои́т `ShadowMap = 1024`
/// (`Documents/cossacks/profiles/Zina/profile.cfg:17`, при `:18
/// ShadowMapEnabled = True` и `:20 ShaderType = stSM30`). Шаг тапа У ОБЪЕКТОВ
/// (`1/shadowSize`) поэтому у нас теперь вдвое мельче, чем на тех кадрах, —
/// полутень на стене дома и на юните выйдет вдвое у́же эталонной. У ЗЕМЛИ
/// шаг `1/512` от размера карты не зависит вовсе (§4 спеки), так что замер
/// тени юнита НА ТРАВЕ (планка N-C75) этой оговоркой не задет.
fn shadow_map_size_def(map_size: u32) -> ShaderDefVal {
    ShaderDefVal::UInt(SHADOW_MAP_SIZE_DEF.into(), map_size.max(1))
}

/// Кладёт [`shadow_map_size_def`] во все стадии пайплайна.
///
/// В оба списка, а не только во фрагментный: один и тот же `.wgsl` собирается
/// и основным проходом, и prepass'ом (`user_specialize` зовётся и оттуда —
/// `bevy_pbr-0.19.0/src/prepass/mod.rs:366-374`), а неизвестный `#{…}` — ошибка
/// сборки шейдера, а не пустая строка.
fn push_shadow_map_size(descriptor: &mut RenderPipelineDescriptor, size: u32) {
    let def = shadow_map_size_def(size);
    descriptor.vertex.shader_defs.push(def.clone());
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.push(def);
    }
}

/// Сдвиг глубины КАСТЕРА при записи в карту теней — `glPolygonOffset` оригинала.
///
/// Это ЕДИНСТВЕННЫЙ сдвиг тени в оригинале: в шейдерах никаких смещений по
/// нормали нет (`unit.smx9.id8.frag:48-63`), а карта строится с включённым
/// `GL_POLYGON_OFFSET_FILL`. Числа и порядок аргументов сняты с бинаря, а не
/// подобраны по кадру:
///
/// * конструктор карты теней `0x0081bf4c` кладёт `+0xcc = 0x41200000` (10.0) и
///   `+0xd0 = 0x40000000` (2.0);
/// * проход построения карты `0x0081e438` пушит их (`0x0081e647`:
///   `push [ebx+0xcc]`, `0x0081e64d`: `push [ebx+0xd0]`) в установщик
///   `0x0088fc48` и тут же включает состояние `0x1a`, а после отрисовки
///   кастеров (`0x0081e797`) возвращает прежнюю пару;
/// * установщик `0x0088fc48` пушит их обратно в GL как `push [ebp+8]` (2.0),
///   `push [ebp+0xc]` (10.0) — при передаче справа налево ПЕРВЫЙ аргумент
///   `glPolygonOffset` тот, что запушен последним, то есть `factor = 10.0`,
///   `units = 2.0`.
///
/// `factor` — это `slope_scale` wgpu, `units` — `constant`; семантика та же
/// (offset = factor·максимальный наклон глубины + units·минимально различимая
/// разность).
///
/// ЗНАК ОБРАТНЫЙ ОРИГИНАЛУ: у Bevy глубина реверсивная — сравнение теневого
/// сэмплера `CompareFunction::GreaterEqual`
/// (`bevy_pbr-0.19.0/src/render/light.rs:263` — это `directional_light_
/// comparison_sampler`; на `:257` лежит сэмплер ТОЧЕЧНОГО света, солнца он не
/// касается), то есть «дальше от света» это МЕНЬШЕ, а не больше. Сдвиг «от
/// света», который у GL положителен, у нас отрицателен.
const SHADOW_POLYGON_OFFSET: DepthBiasState = DepthBiasState {
    constant: -2,
    slope_scale: -10.0,
    clamp: 0.0,
};

/// Ставит [`SHADOW_POLYGON_OFFSET`] пайплайну карты теней СОЛНЦА — и только
/// ему: `UNCLIPPED_DEPTH_ORTHO` взводится ровно для теневого вида
/// направленного света (`bevy_pbr-0.19.0/src/render/light.rs:2224-2228`), в
/// основном проходе и в перспективных тенях этого бита нет. Сдвиг глубины в
/// основном проходе двигал бы саму геометрию.
fn push_shadow_caster_bias(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey) {
    if !mesh_key.contains(MeshPipelineKey::UNCLIPPED_DEPTH_ORTHO) {
        return;
    }
    if let Some(depth) = descriptor.depth_stencil.as_mut() {
        depth.bias = SHADOW_POLYGON_OFFSET;
    }
}

/// Материал толпы: VAT-текстуры + диффузка DXT5 (альфа = маска масти,
/// материал Opaque — альфа в прозрачность не идёт) + storage инстансов.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
#[bind_group_data(VatKey)]
pub struct VatMaterial {
    /// Свойство каждой части, включая дочерние меши. В GPU uniform не входит.
    cull_back: bool,
    #[texture(0, sample_type = "float", filterable = false)]
    pub vat_pos: Handle<Image>,
    #[texture(1, sample_type = "float", filterable = false)]
    pub vat_nrm: Handle<Image>,
    #[texture(2)]
    #[sampler(3)]
    pub diffuse: Handle<Image>,
    #[storage(4, read_only)]
    pub instances: Handle<ShaderBuffer>,
    /// Параметры каждой части, включая маску масти и продукты света.
    #[uniform(5)]
    surface: VatSurface,
    /// Маска пелены тумана ([`FogVeil`]): у оригинала туман — ПОВЕРХНОСТЬ
    /// поверх сцены, юнит под ней рисуется всегда и гаснет ею
    /// (`docs/spec/fog-of-war.md` §6.2, §8).
    #[texture(6)]
    #[sampler(7)]
    pub fog_mask: Option<Handle<Image>>,
    /// Те же поля, что у [`FogVeil::params`]: xy — размер карты в тайлах,
    /// z — есть ли маска, w — запас.
    #[uniform(8)]
    pub fog_params: Vec4,
    /// `ShadowBlendingDiffuse` статической таблицы палитры в rgb, w — запас:
    /// лето `140,140,140` (`colors.lib:33`), зима `180,180,200` (`:96`).
    /// Таблицу выбирает сезон карты (`GetSeasonType = 2` ->
    /// `SetCurrentColorTableIndex(6)`, `onloadfull.inc:70-72`), поэтому число
    /// не может быть константой шейдера — оно свойство МАТЧА
    /// (`client::logic::season::shadow_tint`).
    #[uniform(9)]
    pub shadow_tint: Vec4,
}

/// Параметры растеризации входят в ключ основного и теневого проходов.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct VatKey {
    cull_back: bool,
}

impl From<&VatMaterial> for VatKey {
    fn from(material: &VatMaterial) -> Self {
        Self {
            cull_back: material.cull_back,
        }
    }
}

/// Один uniform на часть модели, общий для всех инстансов этой части.
#[derive(ShaderType, Clone, Copy, Debug, PartialEq)]
struct VatSurface {
    /// x — плоские нормали, y — маска масти (tfRGBA, misc.script:5072).
    params: Vec4,
    /// RGB — эмиссия и фоновый свет, W — степень блика.
    ambient: Vec4,
    /// RGB — рассеянный свет, W — альфа материала.
    diffuse: Vec4,
    specular: Vec4,
}

impl VatSurface {
    fn new(material: Option<&importer::MaterialProperties>, team_mask: bool) -> Self {
        use importer::text::{FaceProperties, Rgba};
        // Только для модели без секции .mat сохраняем прежний свет
        // refunit.mat:81–106. Маска берётся из самой части независимо от DDS.
        let front = material.map(|m| m.front).unwrap_or(FaceProperties {
            ambient: Rgba::splat(0.25),
            diffuse: Rgba::splat(0.78125),
            specular: Rgba::splat(0.5),
            emission: Rgba::splat(0.0),
            shininess: 32,
        });
        let [ambient, diffuse, specular] = light_products(&front);
        Self {
            params: Vec4::new(0.0, f32::from(team_mask), 0.0, 0.0),
            ambient,
            diffuse,
            specular,
        }
    }
}

impl Material for VatMaterial {
    fn vertex_shader() -> ShaderRef {
        // Шейдер вшит в exe (embedded_asset): при прямом запуске бинарника
        // assets-корень — папка exe, файл с диска молча бы не нашёлся.
        "embedded://cossacks_remake/render/vat.wgsl".into()
    }
    fn fragment_shader() -> ShaderRef {
        "embedded://cossacks_remake/render/vat.wgsl".into()
    }
    // Тени: shadow map юнитов рисуется prepass-вершинником с той же
    // VAT-деформацией (иначе тень — от недеформированного кадра 0 меша).
    // Фрагмент для prepass НЕ задаём: у shadow-прохода нет целей и без
    // фрагмента он остаётся чистым depth-only растром наших вершин.
    fn prepass_vertex_shader() -> ShaderRef {
        "embedded://cossacks_remake/render/vat_prepass.wgsl".into()
    }
    // ВНИМАНИЕ: Mask здесь — рычаг пайплайна, а не прозрачность. Для
    // Opaque-материала Bevy 0.19 собирает shadow-пайплайн «depth-only
    // opaque» и ПОДМЕНЯЕТ материал-биндгруппу пустым layout'ом
    // (bevy_pbr::render::light::specialize_shadows → is_depth_only_opaque,
    // bevy_pbr::prepass::PrepassPipeline::specialize) — наш теневой
    // вершинник не смог бы читать VAT-текстуру и storage инстансов.
    // AlphaMode::Mask взводит MeshPipelineKey::MAY_DISCARD, и тени идут
    // полным путём с настоящей материал-группой. Дискарда в наших шейдерах
    // нет ни в одном проходе: альфа диффузки — маска масти, силуэт тени
    // полный, ранний depth-тест не теряется. В основном проходе материал
    // уходит из фазы Opaque3d в AlphaMask3d — она так же биннится и
    // мультидроится, картинка и батчинг не меняются.
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Mask(0.5)
    }
    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // to_bevy: обмен Y/Z и инверсия X вместе сохраняют обход.
        // Для fcNoCull (включая части кораблей) рисуем обе стороны.
        descriptor.primitive.front_face = FrontFace::Ccw;
        descriptor.primitive.cull_mode = key.bind_group_data.cull_back.then_some(Face::Back);
        // шаг девяти тапов тени = 1/сторона карты теней (`vat.wgsl`)
        push_shadow_map_size(descriptor, crate::perfprobe::shadow_map_size());
        push_shadow_caster_bias(descriptor, key.mesh_key);
        Ok(())
    }
}

/// Масть игрока у СТАТИЧЕСКОГО меша (здания, стены, руины, леса, обломки) —
/// `custColor` оригинала поверх `StandardMaterial`.
///
/// У юнитов цвет едет пер-инстансом в storage-буфере ([`VatMaterial`]), а
/// здание — обычная сущность с обычным материалом, поэтому цвет здесь
/// свойство МАТЕРИАЛА: на пару (текстура, цвет владельца) заводится свой
/// хэндл (кэш — [`crate::buildings::BuildingRes`]).
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct TeamTint {
    /// xyz — `gKeyColor` владельца, w — включена ли маска (`tfRGBA`).
    /// Дефолт `(0,0,0,0)` = без масти, как дефолт uniform'а оригинала
    /// (`shaders.ref:80-85`).
    #[uniform(100)]
    pub cust_color: Vec4,
    /// Призрак планируемой постройки (`docs/spec/build-ghost.md` §4.6):
    /// `x` — константная выходная альфа фрагмента (`color.a =
    /// gl_FrontMaterial.diffuse.a`, `build.frag:24`), `yzw` — красный «свет
    /// запрета» (`Emission` эффекта `blink`, `unit.script:6793-6795`), который
    /// в оригинале умножается на текстуру. Дефолт `(1,0,0,0)` — обычное
    /// здание: непрозрачно, без свечения (`refbuilding.mat:87-98`).
    #[uniform(101)]
    pub ghost: Vec4,
    /// Маска пелены тумана ([`FogVeil`]). Здание под туманом оригинал РИСУЕТ
    /// и тень его кладёт всегда — чернит его поверхность тумана
    /// (`docs/spec/fog-of-war.md` §6.2, §8), поэтому пелена сидит в самом
    /// материале здания, а не в переключателе `Visibility`.
    #[texture(102)]
    #[sampler(103)]
    pub fog_mask: Option<Handle<Image>>,
    /// Те же поля, что у [`FogVeil::params`].
    #[uniform(104)]
    pub fog_params: Vec4,
    /// `ShadowBlendingDiffuse` статической таблицы палитры в rgb, w — запас:
    /// лето `140,140,140` (`colors.lib:33`), зима `180,180,200` (`:96`).
    /// Таблицу выбирает сезон карты (`GetSeasonType = 2` ->
    /// `SetCurrentColorTableIndex(6)`, `onloadfull.inc:70-72`), поэтому число
    /// не может быть константой шейдера — оно свойство МАТЧА
    /// (`client::logic::season::shadow_tint`).
    #[uniform(105)]
    pub shadow_tint: Vec4,
    /// RGB произведений света на Ambient и Diffuse части. При отсутствии
    /// материала у модели w = 0 выбирает запасные параметры refbuilding.
    #[uniform(106)]
    pub building_light: [Vec4; 2],
}

/// Значение `ghost` у обычного (не призрачного) объекта: альфа 1, эмиссии нет.
const SOLID: Vec4 = Vec4::new(1.0, 0.0, 0.0, 0.0);

/// Умолчание `shadow_tint` — летняя таблица палитры (`colors.lib:33`).
/// Настоящий тон материалу раздаёт [`sync_fog_veil`] по сезону карты; до
/// прихода мира сезон неизвестен, и лето здесь то же умолчание, что у
/// `MapOptions::default` (`sim::start`).
pub const SUMMER_SHADOW: Vec4 = Vec4::new(
    client::logic::season::SHADOW_TINT_SUMMER[0],
    client::logic::season::SHADOW_TINT_SUMMER[1],
    client::logic::season::SHADOW_TINT_SUMMER[2],
    0.0,
);

impl Default for TeamTint {
    fn default() -> Self {
        Self {
            cust_color: Vec4::ZERO,
            ghost: SOLID,
            fog_mask: None,
            fog_params: Vec4::ZERO,
            shadow_tint: SUMMER_SHADOW,
            building_light: [Vec4::ZERO; 2],
        }
    }
}

impl TeamTint {
    /// `_misc_ApplyKeyColorRecursiveChild` (`misc.script:5070-5073`): цвет вне
    /// `0..gc_MaxColorCount` не применяется вовсе, `a = 1` только у материала
    /// с маской.
    pub fn new(color: u8, team_mask: bool) -> Self {
        if !playercolor::applies(color) {
            return Self::default();
        }
        let c = playercolor::key_color(color);
        let a = if team_mask { 1.0 } else { 0.0 };
        Self {
            cust_color: Vec4::new(c[0], c[1], c[2], a),
            ..Self::default()
        }
    }

    /// Тот же материал, но с ветки призрака: масть и текстура на месте
    /// (`UseColor = False`, `UseDiffuse = False` — эффект `blink` цвет не
    /// трогает, `unit.script:6738-6739, 6783`), меняются только альфа и
    /// «свет запрета».
    pub fn ghost(color: u8, team_mask: bool, alpha: f32, emissive: Vec3) -> Self {
        Self {
            ghost: Vec4::new(alpha, emissive.x, emissive.y, emissive.z),
            ..Self::new(color, team_mask)
        }
    }
}

impl MaterialExtension for TeamTint {
    fn fragment_shader() -> ShaderRef {
        "embedded://cossacks_remake/render/team_tint.wgsl".into()
    }

    /// `ZWrite = True` у эффекта `blink` (`unit.script:6756`): призрак пишет
    /// глубину, хотя и полупрозрачен. Bevy для прозрачных фаз запись глубины
    /// выключает (`mesh.rs:3392-3406`), и тогда полупрозрачный меш блендит сам
    /// с собой все свои слои — стены, изнанку, кровлю, — набирая плотность
    /// вместо честных 0.5. Возвращаем, как в оригинале; на непрозрачных
    /// зданиях прозрачные ключи не взводятся и правка их не касается.
    fn specialize(
        _pipeline: &bevy::pbr::MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: bevy::pbr::MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let pass = key
            .mesh_key
            .intersection(MeshPipelineKey::BLEND_RESERVED_BITS);
        let blended = pass == MeshPipelineKey::BLEND_ALPHA
            || pass == MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA;
        if blended {
            if let Some(ds) = descriptor.depth_stencil.as_mut() {
                ds.depth_write_enabled = Some(true);
            }
        }
        // шаг девяти тапов тени = 1/сторона карты теней (`team_tint.wgsl`)
        push_shadow_map_size(descriptor, crate::perfprobe::shadow_map_size());
        push_shadow_caster_bias(descriptor, key.mesh_key);
        Ok(())
    }
}

/// Материал статического меша с мастью игрока.
pub type TintedMaterial = ExtendedMaterial<StandardMaterial, TeamTint>;

/// Пелена тумана НА ОБЪЕКТЕ окружения плюс СВЕТ ОРИГИНАЛА для классов
/// `Default`/`None` (`render/fog_veil.wgsl`).
///
/// У оригинала туман перекрывает объекты поверхностью, а не прячет их
/// (`docs/spec/fog-of-war.md` §6.2), поэтому дерево у границы гаснет тем же
/// плавным скатом, что и земля под ним. Мы читаем ту же маску, что натянута
/// на полотно пелены ([`crate::fow`]).
///
/// Свет: камни, телеги, бочки и прочее окружение рисуются шейдером, который
/// движок выбирает САМ — их актор шейдера не называет, `ShaderID = -1`
/// (`ref/refobj.actor:41-43`, `shaders-catalog.md` §4.4). Это классы
/// `Default` (`shaders.lib:952-977` в ветке SM30 — дефолт по
/// `config.res:375`: `def.ppl.sm.vert` + `def.ppl.smx9.frag`) и `None`
/// (`shaders.lib:978-1003`: `pvl.vert` + `pvl.frag`). Шейдер у нас один:
/// класс `None` — это тот же кадр при выключенных тенях, а на SM20 он ещё и
/// текстуально равен `Default` без блока тени (тест
/// `env_class_none_is_the_sm20_default_without_shadow`).
///
/// РАСТИТЕЛЬНОСТЬ СЮДА ВХОДИТ НАМЕРЕННО (N-C17a-6). Её акторы наследуют
/// `ref/reftree.actor`, а он ставит `ShaderID = 6` (`reftree.actor:3-4`) —
/// класс `Custom[6]`, `tree.ppl.id6.*` (`shaders.lib:1430-1432`). Цепочка
/// `.prop → LODActorName → .actor → refurl → ShaderID` пройдена по всей
/// таблице объектов штампов: 104 объекта растительности идут классом id6,
/// 23 каменных — классом `Default` (тест
/// `envnodes::tests::vegetation_objects_declare_the_tree_shader_class`).
/// Один шейдер на оба класса — не упрощение: на не-ATI дефолте id6 РАВЕН
/// `Default`. Дифф файлов целиком: `tree.ppl.id6.frag` против
/// `def.ppl.smx9.frag` — только `VLUMIN_FACTOR`/`postProc` и четыре строки
/// `lumcont` ВНУТРИ `if(vertexColor==1)` (`tree.ppl.id6.frag:22-30`) при
/// тождественно нулевом юниформе; `tree.ppl.id6.vert` против
/// `def.ppl.sm.vert` — только `#vendor_ifdef ATI` (`:17-20`). Множитель
/// `VCOLOR_FACTOR 2.5` классу деревьев не принадлежит: он и в вершиннике
/// `Default` (`def.ppl.sm.vert:1, 26`).
///
/// Материал у каждого объекта СВОЙ ([`FogVeil::lit`]), поэтому продукты
/// «материал × свет» едут в материал уникой, а не константой шейдера, как у
/// юнита (`vat.wgsl`) и здания (`team_tint.wgsl`).
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct FogVeil {
    /// Маска видимости; `None` — материал создан до прихода карты.
    #[texture(100)]
    #[sampler(101)]
    pub mask: Option<Handle<Image>>,
    /// xy — размер карты в тайлах, z — есть ли маска (0 — тумана не
    /// применяем: у пустого биндинга Bevy подставляет БЕЛУЮ текстуру, а это
    /// альфа 1, то есть сплошная чернота), w — запас.
    #[uniform(102)]
    pub params: Vec4,
    /// `gl_FrontLightModelProduct.sceneColor + gl_FrontLightProduct[0].ambient`
    /// (`def.ppl.smx9.frag:15`) в rgb, `gl_FrontMaterial.shininess` (`:17`) в w.
    #[uniform(103)]
    pub light_ambient: Vec4,
    /// `gl_FrontLightProduct[0].diffuse` (`:16`) в rgb, `gl_FrontMaterial
    /// .diffuse.a` (`:29` — множитель выходной альфы) в w.
    #[uniform(104)]
    pub light_diffuse: Vec4,
    /// `gl_FrontLightProduct[0].specular` (`:17`) в rgb; w — ВЫКЛЮЧАТЕЛЬ
    /// света оригинала: 1 — считаем по формуле классов `Default`/`None`,
    /// 0 — материал ещё живёт на штатном PBR Bevy (декаль пашни: у неё свой
    /// класс `Decal`, кирпич N-C17a-8).
    #[uniform(105)]
    pub light_specular: Vec4,
    /// `ShadowBlendingDiffuse` статической таблицы палитры в rgb, w — запас:
    /// лето `140,140,140` (`colors.lib:33`), зима `180,180,200` (`:96`).
    /// Таблицу выбирает сезон карты (`GetSeasonType = 2` ->
    /// `SetCurrentColorTableIndex(6)`, `onloadfull.inc:70-72`), поэтому число
    /// не может быть константой шейдера — оно свойство МАТЧА
    /// (`client::logic::season::shadow_tint`).
    #[uniform(106)]
    pub shadow_tint: Vec4,
}

/// Свет статической таблицы 0 палитры `env/colors/colors.lib` — тот же
/// источник, что у юнита (`vat.wgsl`) и здания (`team_tint.wgsl`): объект
/// окружения, солдат рядом с ним и земля под ними не имеют права разъехаться.
/// Числа держит тест `env_light_is_the_product_of_the_original_data`.
const LS_AMBIENT: f32 = 0.549_019_6; // colors.lib:27 — 140/255
const LS_DIFFUSE: f32 = 0.941_176_5; // colors.lib:28 — 240/255
const LS_SPECULAR: f32 = 0.501_960_8; // colors.lib:29 — 128/255
/// `lightModelAmbient` — `Ambient` палитры (`colors.lib:24` = 255), а не
/// GL-умолчание 0.2. Допущение `shaders-plan.md` §6 п.6, замеренное на
/// здании кирпичом N-C17a-3 (кадр `editor.parity-austria`: отношение «стена
/// в тени / крыша на солнце» 0.889 против 0.884 у оригинала при 1.0 и 0.831
/// при 0.2).
const LIGHT_MODEL_AMBIENT: f32 = 1.0;

/// Статическая палитра 0 × FrontProperties для юнитов, зданий и окружения (§4.3).
pub(crate) fn light_products(front: &importer::text::FaceProperties) -> [Vec4; 3] {
    let scene = |c: f32, e: f32| e + c * (LIGHT_MODEL_AMBIENT + LS_AMBIENT);
    let a = front.ambient;
    let e = front.emission;
    let d = front.diffuse;
    let s = front.specular;
    [
        Vec4::new(
            scene(a.r, e.r),
            scene(a.g, e.g),
            scene(a.b, e.b),
            f32::from(front.shininess),
        ),
        Vec4::new(d.r * LS_DIFFUSE, d.g * LS_DIFFUSE, d.b * LS_DIFFUSE, d.a),
        Vec4::new(s.r * LS_SPECULAR, s.g * LS_SPECULAR, s.b * LS_SPECULAR, 1.0),
    ]
}

impl FogVeil {
    /// Продукты «материал × свет» объекта окружения из его `FrontProperties`.
    ///
    /// GL-продукт: `FrontLightProduct[0].X = материал.X ⊙ свет.X`,
    /// `sceneColor = материал.emission + материал.ambient ⊙ lightModelAmbient`
    /// (`shaders-plan.md` §4.3). Материалы окружения расходятся по числам:
    /// `refbase.mat:81-106` даёт A 0.25 / D 0.78125 / S 0 / shin 16, а
    /// `env.mat` переопределяет амбиент у половины объектов — ель 0.125
    /// (`env.mat:7-9`), камни 0.4 (`env.mat:31-33`), — поэтому продукт
    /// считается на каждый материал, а не константой на все.
    pub fn lit(mut self, front: &importer::text::FaceProperties) -> Self {
        [self.light_ambient, self.light_diffuse, self.light_specular] = light_products(front);
        self
    }
}

impl MaterialExtension for FogVeil {
    fn fragment_shader() -> ShaderRef {
        "embedded://cossacks_remake/render/fog_veil.wgsl".into()
    }

    fn specialize(
        _pipeline: &bevy::pbr::MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: bevy::pbr::MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // шаг девяти тапов тени = 1/сторона карты теней (`fog_veil.wgsl`)
        push_shadow_map_size(descriptor, crate::perfprobe::shadow_map_size());
        push_shadow_caster_bias(descriptor, key.mesh_key);
        Ok(())
    }
}

/// Материал объекта окружения: обычный `StandardMaterial` плюс пелена тумана.
pub type FoggedMaterial = ExtendedMaterial<StandardMaterial, FogVeil>;

/// Маска пелены и размер карты — для материалов окружения. Ставится
/// [`crate::fow::update`] в тот же кадр, когда рождается полотно тумана, и
/// читается при создании материала ([`crate::envnodes`]).
#[derive(Resource, Default)]
pub struct FogVeilRes {
    pub mask: Option<Handle<Image>>,
    /// Размер карты в тайлах.
    pub extent: Vec2,
    /// Включён ли туман вообще (`gbool_editor_fogofwar`, Ctrl+F, редактор,
    /// конец матча). Выключенный туман обязан снимать пелену С ОБЪЕКТОВ:
    /// полотно прячется, а МАСКА остаётся лежать последней — тёмной, — и без
    /// этого флага объекты остались бы чёрными на освещённой земле (замер
    /// `client.fogenemy.off.png` до правки: чёрные силуэты отрядов и деревьев
    /// при снятом Ctrl+F тумане).
    pub enabled: bool,
    /// Зимняя ли карта ([`client::Game::winter`]): от неё тон тени всей сцены
    /// — `ShadowBlendingDiffuse` таблицы 6 вместо таблицы 0
    /// (`dogenerate.inc:2075-2077`, `colors.lib:96`). Пелена раздаётся ВСЕМ
    /// трём семействам материалов одной системой ([`sync_fog_veil`]), и тон
    /// тени едет тем же ходом, чтобы юнит, здание и дерево в одной тени не
    /// разъехались.
    pub winter: bool,
}

impl FogVeilRes {
    /// Расширение для нового материала окружения. Свет объекту назначает
    /// [`FogVeil::lit`] по его `.mat`; без него материал остаётся на штатном
    /// PBR Bevy (`light_specular.w = 0`).
    pub fn veil(&self) -> FogVeil {
        FogVeil {
            mask: self.mask.clone(),
            params: Vec4::new(
                self.extent.x,
                self.extent.y,
                if self.mask.is_some() && self.enabled {
                    1.0
                } else {
                    0.0
                },
                0.0,
            ),
            shadow_tint: shadow_tint(self.winter),
            ..default()
        }
    }
}

/// Тон тени сезона в виде uniform'а: rgb — байты палитры, w — запас.
pub fn shadow_tint(winter: bool) -> Vec4 {
    let t = client::logic::season::shadow_tint(winter);
    Vec4::new(t[0], t[1], t[2], 0.0)
}

/// Материал, который умеет гасить себя пеленой тумана.
///
/// Три материала носят одни и те же три биндинга (маска, сэмплер,
/// параметры) под разными номерами: окружение — [`FogVeil`], здания —
/// [`TeamTint`], юниты — [`VatMaterial`]. Трейт нужен ровно затем, чтобы
/// маску во все три раздавала ОДНА система [`sync_fog_veil`].
pub trait FogVeiled {
    fn set_veil(&mut self, veil: &FogVeil);
}

impl FogVeiled for FoggedMaterial {
    fn set_veil(&mut self, veil: &FogVeil) {
        // Только маска и её параметры: остальные поля расширения — продукты
        // «материал × свет» ЭТОГО объекта ([`FogVeil::lit`]), и раздача
        // тумана не имеет права их затирать.
        self.extension.mask = veil.mask.clone();
        self.extension.params = veil.params;
        self.extension.shadow_tint = veil.shadow_tint;
    }
}

impl FogVeiled for TintedMaterial {
    fn set_veil(&mut self, veil: &FogVeil) {
        self.extension.fog_mask = veil.mask.clone();
        self.extension.fog_params = veil.params;
        self.extension.shadow_tint = veil.shadow_tint;
    }
}

impl FogVeiled for VatMaterial {
    fn set_veil(&mut self, veil: &FogVeil) {
        self.fog_mask = veil.mask.clone();
        self.fog_params = veil.params;
        self.shadow_tint = veil.shadow_tint;
    }
}

/// Повод пройтись по хранилищу материалов: какая маска стояла в прошлый раз,
/// какого размера была карта и сколько материалов было ([`sync_fog_veil`]).
type VeilState = (Option<AssetId<Image>>, Vec2, bool, usize, bool);

/// Маска пелены — во ВСЕ материалы, которые ею гасятся.
///
/// Два повода пройтись по хранилищу:
///
/// * сменилась маска (новая карта, другой размер). Материал живёт дольше
///   матча (кэши моделей переживают выход в меню), а маска у новой карты
///   своя; без этого объекты второго матча читали бы текстуру первого;
/// * материалов стало больше — родился новый (класс юнита, цвет владельца,
///   текстура здания). Он приходит на свет без маски, и без раздачи чужое
///   здание светилось бы сквозь туман;
/// * туман выключили или включили (Ctrl+F, редактор, конец матча) — маска
///   остаётся тёмной, поэтому выключатель едет отдельным полем.
///
/// Проверка стоит длину хранилища, то есть ничего; обход идёт только в кадр
/// события. Система живёт в `PostUpdate`: материалы рождаются в `Update`
/// (`setup_vat`, `sync_buildings`), и так новорождённый получает маску в тот
/// же кадр, до извлечения в рендер-мир, — иначе он мелькнул бы незатемнённым.
pub fn sync_fog_veil<M: Asset + FogVeiled>(
    res: Res<FogVeilRes>,
    mut mats: ResMut<Assets<M>>,
    mut last: Local<Option<VeilState>>,
) {
    let now = (
        res.mask.as_ref().map(Handle::id),
        res.extent,
        res.enabled,
        mats.len(),
        res.winter,
    );
    if *last == Some(now) {
        return;
    }
    *last = Some(now);
    let veil = res.veil();
    let ids: Vec<AssetId<M>> = mats.iter().map(|(id, _)| id).collect();
    for id in ids {
        if let Some(mut m) = mats.get_mut(id) {
            m.set_veil(&veil);
        }
    }
}

pub(crate) const GROUND_IDS: bevy::mesh::MeshVertexAttribute = bevy::mesh::MeshVertexAttribute::new(
    "GroundLayers",
    0x474e_0000,
    bevy::render::render_resource::VertexFormat::Uint32,
);
pub(crate) const GROUND_UV: [bevy::mesh::MeshVertexAttribute; 3] = [
    bevy::mesh::MeshVertexAttribute::new(
        "GroundUv1",
        0x474e_0001,
        bevy::render::render_resource::VertexFormat::Float32x2,
    ),
    bevy::mesh::MeshVertexAttribute::new(
        "GroundUv2",
        0x474e_0002,
        bevy::render::render_resource::VertexFormat::Float32x2,
    ),
    bevy::mesh::MeshVertexAttribute::new(
        "GroundUv3",
        0x474e_0003,
        bevy::render::render_resource::VertexFormat::Float32x2,
    ),
];

/// Материал грунта (`render/ground.wgsl`).
///
/// Клетка земли у оригинала смешивает до четырёх блоков — по одному на угол
/// (`cossacks.exe` FUN_008326b8 @ 0x008326b8), а какую часть клетки красит
/// слой, говорит маска из атласа блока (`hf.pvl.smx3.frag:13-14`,
/// FUN_00544548 @ 0x00544548). Нижний слой кладётся без маски, каждый
/// следующий — с ней. У массива DDS один проход на клетку с подготовленными
/// весами. При несовместимых текстурах остаётся послойное смешивание.
///
/// Почему не `StandardMaterial`: у террейна оригинала нет ни блика, ни
/// френеля, ни карты окружения, ни кластеризованных источников — весь его
/// свет это `tex·(ambient + diffuse·n·l)` (`hf.pvl.smx9.frag`,
/// `editor-parity.md` §4.3), а земля кроет экран целиком и стои́т дороже
/// всего остального вместе (`perf-plan.md` §10.11).
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct GroundMaterial {
    /// `texUnit0` оригинала — цвет блока по UV0.
    #[texture(0)]
    #[sampler(1)]
    pub tile: Option<Handle<Image>>,
    #[texture(5, dimension = "2d_array")]
    #[sampler(6)]
    pub array: Option<Handle<Image>>,
    /// Коэффициенты вклада слоёв или альфа исходного атласа на резервном пути.
    #[texture(2)]
    #[sampler(3)]
    pub mask: Option<Handle<Image>>,
    /// Слой стыка: альфу даёт маска, значит режим — смешивание.
    pub masked: bool,
    /// `ShadowBlendingDiffuse` палитры сезона в rgb, w — запас (см.
    /// [`shadow_tint`]). У земли он свой uniform, а не общий с объектами:
    /// материала-расширения у неё нет, пелену тумана она не носит.
    #[uniform(4)]
    pub shadow_tint: Vec4,
    /// Ключ порядка прозрачной очереди (`scene::ground_layer_bias`); у Bevy
    /// 0.19 `depth_bias` — именно ключ сортировки, а не сдвиг глубины.
    pub bias: f32,
}

impl Material for GroundMaterial {
    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if !layout.0.contains(GROUND_IDS) {
            return Ok(());
        }
        let mut attrs = vec![
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_NORMAL.at_shader_location(1),
            Mesh::ATTRIBUTE_UV_0.at_shader_location(2),
            GROUND_IDS.at_shader_location(7),
        ];
        if layout.0.contains(GROUND_UV[0]) {
            attrs.push(Mesh::ATTRIBUTE_UV_1.at_shader_location(3));
        }
        descriptor.vertex.shader_defs.push("GROUND_ARRAY".into());
        descriptor
            .fragment
            .as_mut()
            .unwrap()
            .shader_defs
            .push("GROUND_ARRAY".into());
        for (i, attr) in GROUND_UV.iter().enumerate() {
            if layout.0.contains(*attr) {
                attrs.push(attr.at_shader_location(4 + i as u32));
                let name = format!("GROUND_LAYER_{}", i + 1);
                descriptor.vertex.shader_defs.push(name.clone().into());
                descriptor
                    .fragment
                    .as_mut()
                    .unwrap()
                    .shader_defs
                    .push(name.into());
            }
        }
        descriptor.vertex.buffers = vec![layout.0.get_layout(&attrs)?];
        Ok(())
    }
    fn fragment_shader() -> ShaderRef {
        "embedded://cossacks_remake/render/ground.wgsl".into()
    }
    /// Вершинник — СВОЙ, а не штатный меш-шейдер Bevy: у оригинала свет земли
    /// повершинный (`hf.pvl.sm.vert:38` кладёт `ambient+diffuse` в
    /// интерполянт), и посчитать его негде, кроме вершины (кирпич N-C17a-5).
    fn vertex_shader() -> ShaderRef {
        "embedded://cossacks_remake/render/ground.wgsl".into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        if self.masked {
            AlphaMode::Blend
        } else {
            AlphaMode::Opaque
        }
    }
    fn depth_bias(&self) -> f32 {
        self.bias
    }
}

/// Первая четвёрка — новый цикл, длина, фаза и цвет. Вторая — строки
/// исходной позы и её вес. Четвёртая компонента зарезервирована.
pub type VatInstance = [[f32; 4]; 2];

/// Батч класса: общие ассеты + распределитель слотов инстанс-буфера.
/// Слот стабилен на всю жизнь сущности (MeshTag не переписывается).
pub struct ClassBatch {
    pub mesh: Handle<Mesh>,
    pub material: Handle<VatMaterial>,
    pub buffer: Handle<ShaderBuffer>,
    /// AABB по всем кадрам — вешается на каждую сущность (авто-AABB по
    /// кадру 0 «моргал» бы куллингом на махах пикой).
    pub aabb: Aabb,
    /// Номер варианта дочернего меша ([`importer::UnitPart::variant`]):
    /// `None` — часть рисуется всегда, `Some(k)` — только когда аниматор
    /// выбрал этот инструмент ([`client::logic::anim::Animator::tool`]).
    pub variant: Option<u32>,
    pub(crate) wheel: Option<wheels::Mount>,
    motion: Option<Box<naval::Motion>>,
    /// CPU-копия инстансов; len — ёмкость GPU-буфера (степень двойки).
    data: Vec<VatInstance>,
    free: Vec<u32>,
    next: u32,
    /// Сколько слотов батча ЗАНЯТО живыми юнитами. Нужен, чтобы не заливать
    /// на GPU буфер класса, которого на карте нет: буфер заводится сразу на
    /// [`BATCH_MIN_CAPACITY`] и без этого счётчика все ~200 батчей партии
    /// переписывались каждый кадр (замер §10.6).
    live: u32,
    /// Ёмкость живого GPU-буфера; data.len() больше — буфер пересоздаётся.
    gpu_len: usize,
}

const BATCH_MIN_CAPACITY: usize = 64;

impl ClassBatch {
    pub fn alloc(&mut self) -> u32 {
        self.live += 1;
        if let Some(s) = self.free.pop() {
            return s;
        }
        let s = self.next;
        self.next += 1;
        if self.next as usize > self.data.len() {
            let cap = (self.next as usize)
                .next_power_of_two()
                .max(BATCH_MIN_CAPACITY);
            self.data.resize(cap, VatInstance::default());
        }
        s
    }

    pub fn release(&mut self, slot: u32) {
        self.data[slot as usize] = VatInstance::default();
        self.free.push(slot);
        self.live = self.live.saturating_sub(1);
    }

    /// Есть ли в батче хоть один живой юнит — заливать пустой батч незачем.
    pub fn is_live(&self) -> bool {
        self.live > 0
    }

    /// Инстанс: (строка начала цикла, длина, фаза в кадрах, ЦВЕТ владельца —
    /// индекс в `gKeyColor`, не индекс стороны).
    pub fn write(&mut self, slot: u32, v: VatInstance) {
        self.data[slot as usize] = v;
    }
}

/// Составной визуал класса: один батч на часть (`docs/spec/cavalry-actor.md`
/// §6.2). `parts[0]` — родитель (всадник/лафет/корпус), дальше дети (конь,
/// колёса, паруса, инструмент) в порядке `.prop`. Все части делят ОДИН номер
/// кадра (общий `.aaf`) и один слот инстанс-буфера: alloc/release/write идут
/// по всем частям в лок-степе, поэтому их свободные списки не расходятся и
/// слот у частей всегда один и тот же (инвариант ниже).
///
/// Часть с [`ClassBatch::variant`] — сменный инструмент крестьянина: слот в её
/// буфере занят всегда (лок-степ), но сущность на экране заводится ОДНА на
/// юнита, и ей подменяются меш с материалом (см. `scene::sync_units`).
pub struct ClassParts {
    pub parts: Vec<ClassBatch>,
}

impl ClassParts {
    /// Части, которые рисуются всегда (тело, конь, колёса).
    pub fn fixed(&self) -> impl Iterator<Item = &ClassBatch> {
        self.parts.iter().filter(|b| b.variant.is_none())
    }

    /// Батч инструмента с номером `k` (None — такого варианта у класса нет).
    pub fn variant(&self, k: u32) -> Option<&ClassBatch> {
        self.parts.iter().find(|b| b.variant == Some(k))
    }

    /// Есть ли у класса сменные части вообще (набор инструментов крестьянина).
    pub fn has_variants(&self) -> bool {
        self.parts.iter().any(|b| b.variant.is_some())
    }
}

impl ClassParts {
    /// Занять слот во ВСЕХ частях. По инварианту лок-степа все части
    /// возвращают один номер — берём его у части 0.
    pub fn alloc(&mut self) -> u32 {
        let mut slot = 0;
        for (k, b) in self.parts.iter_mut().enumerate() {
            let s = b.alloc();
            if k == 0 {
                slot = s;
            }
        }
        slot
    }

    pub fn write(&mut self, slot: u32, v: VatInstance) {
        for b in &mut self.parts {
            b.write(slot, v);
        }
    }

    pub fn release(&mut self, slot: u32) {
        for b in &mut self.parts {
            b.release(slot);
        }
    }
}

/// Визуал класса юнита (индекс = индекс класса в `World::classes`).
pub enum ClassVisual {
    /// Класс ещё разбирают вне потока кадра (N-P18) — юниты рисуются дисками
    /// и пересоберутся сами, когда батч дозреет (`scene::sync_units`).
    Pending,
    /// Модель не загрузилась — рисуем диски (warn уже выдан).
    Failed,
    Ready(Box<ClassParts>),
}

/// Сколько классов разбирается вне потока кадра ОДНОВРЕМЕННО.
///
/// Не «сколько ядер»: разбор класса — это чтение с диска вперемешку с
/// распаковкой, четыре задачи насыщают диск и оставляют ядра кадру.
const MAX_JOBS: usize = 4;
const VAT_TEXTURE_LIMIT: u32 = 16384;

/// Общие таблицы конвейера моделей: читаются ОДИН раз на процесс и дальше
/// только опрашиваются. За `Arc`, потому что их читает каждая задача разбора.
struct Shared {
    texture_limit: u32,
    /// Темп ходьбы по sid (`walkintervalfactor`) из `extracted/units.ron`.
    walk: std::collections::HashMap<String, f32>,
    /// Привязка анимаций к объектам игры (`.prop` → `acl.lib` → `.acl`).
    binder: importer::acl::AnimBinder,
}

/// Стадия конвейера разбора моделей.
#[derive(Default)]
enum Stage {
    /// Общие таблицы ещё не заказаны.
    #[default]
    Idle,
    /// Общие таблицы читаются вне потока кадра.
    Prelude(Task<Shared>),
    /// Таблицы готовы, классы разбираются.
    Baking,
}

/// Одна часть класса, разобранная вне потока кадра: всё, что можно построить
/// без доступа к хранилищам ассетов. В кадре останется только `Assets::add`.
struct BakedPart {
    motion: Option<Box<naval::Motion>>,
    variant: Option<u32>,
    wheel: Option<wheels::Mount>,
    vat_pos: Image,
    vat_nrm: Image,
    diffuse: Image,
    mesh: Mesh,
    aabb: Aabb,
    team_mask: bool,
    material: Option<importer::MaterialProperties>,
}

/// Класс, разобранный вне потока кадра.
struct BakedClass {
    ship: Option<naval::Ship<Vec<BakedPart>>>,
    idx: u16,
    wreck: Option<(BakedPart, Option<wreck::Clip>)>,
    /// `None` — модель не загрузилась, класс рисуется дисками.
    parts: Option<Vec<BakedPart>>,
    cycles: Option<client::logic::anim::ClassCycles>,
    states: Option<client::logic::aclplay::ClassStates>,
}

/// Батчи по классам (папка игры — ресурс [`crate::GameDirRes`]).
#[derive(Resource, Default)]
pub struct VatRes {
    pub classes: Vec<ClassVisual>,
    ships: Vec<Option<naval::Ship<ClassParts>>>,
    /// Вариант трупа запекается вместе с классом, у него собственные
    /// строки VAT, материал и пул слотов. Индексы классов сима не меняются.
    wrecks: Vec<Option<Box<Wreck>>>,
    /// Темп ходьбы по sid (`walkintervalfactor`, читается из того же
    /// `extracted/units.ron`, которым хост поднимает классы) и привязка
    /// анимаций к объектам игры (`.prop` → `acl.lib` → `.acl` + `.actor` →
    /// `.aaf`). И то и другое строится ОДИН раз на процесс и дальше только
    /// опрашивается по sid класса; `None`, пока их читают (N-P18).
    shared: Option<Arc<Shared>>,
    /// Стадия конвейера разбора вне потока кадра.
    stage: Stage,
    /// Классы в разборе — не больше [`MAX_JOBS`] одновременно.
    jobs: Vec<Task<BakedClass>>,
    /// Сколько классов уже отправлено в разбор.
    queued: usize,
}

struct Wreck {
    parts: ClassParts,
    clip: Option<wreck::Clip>,
}

impl VatRes {
    /// Сколько классов уже разобрано — прогресс «Подготовка моделей… k/n».
    pub fn baked(&self) -> usize {
        self.classes
            .iter()
            .filter(|c| !matches!(c, ClassVisual::Pending))
            .count()
    }

    /// Высота класса над землёй, тайлы — `max.y` самой высокой части AABB.
    ///
    /// По ней считается ДЛИНА ТЕНИ юнита (`scene::sync_unit_shadows`): у
    /// пикинёра с пикой это 1.76, у фрегата 6.47 (`model-scale.md:393-402`),
    /// и одной константой их не накрыть. `None` — класс ещё не разобран.
    pub fn class_height(&self, class: u16) -> Option<f32> {
        match self.classes.get(class as usize) {
            Some(ClassVisual::Ready(p)) => Some(
                p.parts
                    .iter()
                    .map(|b| b.aabb.max().y)
                    .fold(0.0f32, |a, b| a.max(b)),
            ),
            _ => None,
        }
    }

    /// Все части готового класса (для alloc/write/release и спавна детей).
    pub fn parts_mut(&mut self, class: u16) -> Option<&mut ClassParts> {
        match self.classes.get_mut(class as usize) {
            Some(ClassVisual::Ready(p)) => Some(p),
            _ => None,
        }
    }

    pub(crate) fn stage(&mut self, class: u16, stage: usize) -> Option<&mut ClassParts> {
        self.ships
            .get_mut(class as usize)?
            .as_mut()?
            .stages
            .get_mut(stage)
            .filter(|parts| !parts.parts.is_empty())
    }

    pub(crate) fn rocking(&self, class: u16, time: f32) -> Quat {
        let Some(ship) = self.ships.get(class as usize).and_then(Option::as_ref) else {
            return Quat::IDENTITY;
        };
        let frames = &ship.rocking;
        if frames.is_empty() {
            return Quat::IDENTITY;
        }
        let phase = time / 0.033;
        let index = phase as usize % frames.len();
        frames[index].slerp(frames[(index + 1) % frames.len()], phase.fract())
    }

    pub fn corpse_parts_mut(&mut self, class: u16) -> Option<&mut ClassParts> {
        if let Some(Some(wreck)) = self.wrecks.get_mut(class as usize) {
            return Some(&mut wreck.parts);
        }
        match self.classes.get_mut(class as usize) {
            Some(ClassVisual::Ready(parts)) => Some(parts),
            _ => None,
        }
    }

    pub fn corpse_pose(
        &self,
        animator: &client::logic::anim::Animator,
        corpse: &client::logic::interp::Corpse,
    ) -> Option<client::logic::anim::Pose> {
        match self.wrecks.get(corpse.class as usize) {
            // Без подтверждённого ACL оставляем неподвижную нулевую позу
            // новой модели (vat_instance(None, ...)).
            Some(Some(wreck)) => wreck.clip.map(|clip| clip.pose(corpse.seed, corpse.age)),
            _ => animator.death_pose(corpse),
        }
    }
}

pub struct VatRenderPlugin;

impl Plugin for VatRenderPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "vat.wgsl");
        embedded_asset!(app, "vat_prepass.wgsl");
        embedded_asset!(app, "team_tint.wgsl");
        // Пелена тумана на объектах окружения (docs/spec/fog-of-war.md §6.2).
        embedded_asset!(app, "fog_veil.wgsl");
        // Земля обоих слоёв: свет оригинала без PBR (кирпич N-P29).
        embedded_asset!(app, "ground.wgsl");
        // Гладь воды (задача П9) — порт water.dev.frag оригинала.
        embedded_asset!(app, "water.wgsl");
        app.add_plugins(MaterialPlugin::<VatMaterial>::default())
            .add_plugins(MaterialPlugin::<crate::particles::RibbonMaterial>::default())
            .add_plugins(MaterialPlugin::<TintedMaterial>::default())
            .add_plugins(MaterialPlugin::<FoggedMaterial>::default())
            .add_plugins(MaterialPlugin::<GroundMaterial>::default())
            .add_plugins(MaterialPlugin::<water::WaterMaterial>::default())
            .init_resource::<VatRes>()
            .init_resource::<FogVeilRes>()
            // Раздача маски пелены — после всех, кто материалы рождает.
            .add_systems(
                PostUpdate,
                (
                    sync_fog_veil::<FoggedMaterial>,
                    sync_fog_veil::<TintedMaterial>,
                    sync_fog_veil::<VatMaterial>,
                ),
            );
    }
}

/// Разбор моделей ВНЕ ПОТОКА КАДРА (кирпич N-P18).
///
/// Было: по классу за кадр прямо в кадре — 55…150 мс на класс, то есть
/// видимый рывок на каждом первом появлении класса, и 1.4 с в стартовом кадре
/// партии (замер `perf-plan.md` §10.3).
///
/// Стало: чтение `.osm`, бейк VAT, распаковка `.dds` и сборка мешей уходят в
/// `AsyncComputeTaskPool`, а кадр делает только то, чего вне его сделать
/// нельзя, — `Assets::add` и запись в аниматор. Класс, который ещё разбирают,
/// стоит [`ClassVisual::Pending`], и его юниты рисуются дисками: путь
/// «дозрел — пересоберём юнита» в `scene::sync_units` уже был, он же работал
/// для холодного бейка.
///
/// Прогресс «Подготовка моделей… k/n» считает [`VatRes::baked`].
#[allow(clippy::too_many_arguments)] // сборка GPU-ассетов трогает все хранилища
pub fn setup_vat(
    net: Res<NetRes>,
    device: Res<RenderDevice>,
    game_dir: Res<crate::GameDirRes>,
    mut game: ResMut<Game>,
    mut vat_res: ResMut<VatRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    mut materials: ResMut<Assets<VatMaterial>>,
) {
    let Some(world) = net.world() else {
        return;
    };
    let total = world.classes.len();
    let vat = &mut *vat_res;
    if vat.classes.len() < total {
        vat.classes.resize_with(total, || ClassVisual::Pending);
    }
    // Папки игры нет — модели брать неоткуда: все классы сразу на диски.
    let Some(dir) = game_dir.0.as_deref() else {
        for c in &mut vat.classes {
            if matches!(c, ClassVisual::Pending) {
                *c = ClassVisual::Failed;
            }
        }
        return;
    };

    // 1. Общие таблицы (темп ходьбы и привязка анимаций) — один раз, и тоже
    //    вне кадра: `AnimBinder::load` обходит всю папку анимаций игры.
    match &mut vat.stage {
        Stage::Idle => {
            let d = dir.to_path_buf();
            let limit = device
                .limits()
                .max_texture_dimension_2d
                .min(VAT_TEXTURE_LIMIT);
            vat.stage = Stage::Prelude(
                AsyncComputeTaskPool::get().spawn(async move { load_shared(&d, limit) }),
            );
            return;
        }
        Stage::Prelude(task) => {
            let Some(shared) = block_on(poll_once(&mut *task)) else {
                return;
            };
            vat.shared = Some(Arc::new(shared));
            vat.stage = Stage::Baking;
        }
        Stage::Baking => {}
    }
    let Some(shared) = vat.shared.clone() else {
        return;
    };

    // 2. Забрать разобранное. Порядок готовности — любой: класс кладётся на
    //    своё место по индексу, а не в хвост.
    let mut done: Vec<BakedClass> = Vec::new();
    vat.jobs.retain_mut(|t| match block_on(poll_once(&mut *t)) {
        Some(b) => {
            done.push(b);
            false
        }
        None => true,
    });
    for b in done {
        let _s = crate::perfprobe::span("  vat: заливка ассетов");
        install_baked(
            b,
            &mut game,
            vat,
            &mut meshes,
            &mut images,
            &mut buffers,
            &mut materials,
        );
    }

    // 3. Дозаказать работу.
    while vat.jobs.len() < MAX_JOBS && vat.queued < total {
        let idx = vat.queued;
        vat.queued += 1;
        let sid = world.classes[idx].sid.clone();
        let d = dir.to_path_buf();
        let sh = shared.clone();
        vat.jobs.push(
            AsyncComputeTaskPool::get().spawn(async move { bake_class(&d, &sid, idx as u16, &sh) }),
        );
    }
}

/// Общие таблицы конвейера моделей — вне потока кадра.
fn load_shared(dir: &std::path::Path, texture_limit: u32) -> Shared {
    Shared {
        texture_limit,
        walk: read_walk_factors(),
        binder: load_anim_binder(dir),
    }
}

/// Темп ходьбы всех классов из справочника юнитов. Файла нет (клиент запущен
/// без экстракции) — пустая таблица, то есть темп по умолчанию у всех: ронять
/// или тормозить рендер из-за этого нельзя.
fn read_walk_factors() -> std::collections::HashMap<String, f32> {
    match sim::classgen::SpecDb::load(std::path::Path::new("extracted/units.ron")) {
        Ok(db) => {
            let t = walk_factors(&db);
            info!("анимация: темп ходьбы известен у {} классов", t.len());
            t
        }
        Err(e) => {
            warn!("анимация: extracted/units.ron не прочитан ({e:#}) — темп ходьбы по умолчанию");
            std::collections::HashMap::new()
        }
    }
}

/// Привязка анимаций к объектам игры: `.prop` → `acl.lib` → `.acl` + `.actor`
/// и `data/animations` (`AnimBinder::load`). Сколько это стоит, видно в логе:
/// повторно она не строится.
fn load_anim_binder(dir: &std::path::Path) -> importer::acl::AnimBinder {
    let t0 = std::time::Instant::now();
    let binder = importer::acl::AnimBinder::load(dir);
    info!(
        "ACL: привязка анимаций собрана за {:?}, объектов {}",
        t0.elapsed(),
        binder.sids().len()
    );
    binder
}

/// Таблица ACL-состояний класса. Предупреждения о дырах (состояние объявлено
/// контроллером, а клипа у объекта нет — норма оригинала, спека §6 п.1)
/// сводятся в ОДНУ строку на класс: у пехоты их 8 на каждого из 48 объектов,
/// и построчный лог был бы шумом.
fn compile_states(
    binder: &importer::acl::AnimBinder,
    sid: &str,
) -> Option<client::logic::aclplay::ClassStates> {
    let Some(anim) = binder.object(sid) else {
        warn!("{sid}: нет .prop — ACL-состояний у класса не будет");
        return None;
    };
    let (states, warns) = client::logic::aclplay::ClassStates::compile(&anim);
    if states.is_empty() {
        // Контроллера нет вовсе (`FrameAnimationCyclesLibName` пуст) либо
        // промах по `acl.lib` (`framegun_death`, спека §6 п.2) — играем
        // `DefaultFrameAnimationName`, то есть цикл по имени.
        info!("{sid}: контроллера .acl нет — цикл по имени");
        return None;
    }
    info!(
        "ACL {sid}: состояний {}, переходов {}, кадр {} мс, недостижимых состояний {}",
        states.state_names().len(),
        states.transitions().len(),
        states.interval_ms,
        warns.len()
    );
    Some(states)
}

/// Полный разбор класса ВНЕ ПОТОКА КАДРА: части модели → циклы (по части 0) →
/// состояния ACL → бейк/кэш VAT → текстуры и меши в оперативной памяти.
///
/// Ни одного обращения к `Assets`/`World`: наружу выходят самостоятельные
/// `Image`/`Mesh`, которые кадру остаётся только залить в хранилища. Конница,
/// артиллерия и тачки собираются из всадника+коня, лафета+колёс и т.п.
/// (`docs/spec/cavalry-actor.md`).
fn bake_class(dir: &std::path::Path, sid: &str, idx: u16, shared: &Shared) -> BakedClass {
    let bare = BakedClass {
        idx,
        ship: None,
        wreck: None,
        parts: None,
        cycles: None,
        states: None,
    };
    let t0 = std::time::Instant::now();
    let mut part_models = match importer::load_unit_parts(dir, sid) {
        Ok(m) if !m.is_empty() => m,
        Ok(_) => {
            warn!("{sid}: нет ни одной части — рисуем диски");
            return bare;
        }
        Err(e) => {
            warn!("{sid}: модель не загрузилась ({e:#}) — рисуем диски");
            return bare;
        }
    };

    // Циклы — из родителя (часть 0). У всех частей общий `.aaf` и равное
    // число кадров, поэтому одна таблица циклов правит всеми.
    let main = &part_models[0].model;
    let (mut cycles, warns) =
        resolve_cycles(sid, &main.cycles, main.frame_count() as u32, main.fps);
    for w in warns {
        warn!("{w}");
    }
    // Темп ходьбы — из спека юнита, а не из `.aaf` (см. `ClassCycles::walk_factor`).
    cycles.walk_factor = shared.walk.get(sid).copied().unwrap_or(WALK_FACTOR_DEFAULT);
    vat::attach_musket(main, &mut cycles);
    let states = compile_states(&shared.binder, sid);
    let wreck = wreck::sid(sid).and_then(|name| {
        // load_unit загружает только корпус. Новый .prop задаёт свой
        // масштаб и не содержит autochildrenproperty (anim-orphans §5.2).
        let model = importer::load_unit(dir, name)
            .map_err(|e| warn!("{name}: не удалось загрузить обломки ({e:#})"))
            .ok()?;
        let clip = shared
            .binder
            .object(name)
            .and_then(|obj| wreck::Clip::resolve(&obj, model.frame_count() as u32));
        Some((bake_part(&model, name, shared.texture_limit)?, clip))
    });

    let ship = naval::bake(dir, sid, &mut part_models, shared.texture_limit);
    let mut parts = Vec::with_capacity(part_models.len());
    for part in &part_models {
        let Some(mut baked) = bake_part(&part.model, sid, shared.texture_limit) else {
            return bare;
        };
        baked.variant = part.variant;
        if ship.is_some() && part.model.sid != sid {
            baked.motion = naval::motion(&part.model);
        }
        parts.push(baked);
    }
    info!(
        "модель {sid}: разобрана за {:?}, частей {}",
        t0.elapsed(),
        parts.len()
    );
    BakedClass {
        idx,
        ship,
        wreck,
        parts: Some(parts),
        cycles: Some(cycles),
        states,
    }
}

/// GPU extent for the linear frame-major RGBA16Float VAT stream.
fn vat_upload_layout(verts: u32, frames: u32, limit: u32) -> Option<(Extent3d, usize)> {
    if verts == 0 || frames == 0 || limit == 0 {
        return None;
    }
    let texels = u64::from(verts) * u64::from(frames);
    let width = if frames > limit {
        limit
    } else {
        verts.min(limit)
    };
    let height = texels.div_ceil(u64::from(width));
    if height > u64::from(limit) {
        return None;
    }
    let bytes = usize::try_from(u64::from(width) * height * 8).ok()?;
    Some((
        Extent3d {
            width,
            height: height as u32,
            depth_or_array_layers: 1,
        },
        bytes,
    ))
}

/// Одна часть класса вне потока кадра: бейк VAT (кэш по sid части) → текстуры
/// → меш. Хэндлов здесь нет — только данные.
fn bake_part(
    model: &importer::UnitModel,
    class_sid: &str,
    texture_limit: u32,
) -> Option<BakedPart> {
    let t0 = std::time::Instant::now();
    // Масштаб — `scaleproperty.DefaultScale` объекта из `.prop`
    // (`docs/spec/model-scale.md`): пехота 0.5, конница 0.5375, мортира 0.38.
    // У частей композита он уже выровнен по родителю
    // (`importer::load_unit_parts`), поэтому здесь просто `model.scale`.
    let scale = model.scale.xyz;
    let (mut baked, cache_hit) = vat::load_or_bake(&importer::cache_dir(), model, scale);
    info!(
        "VAT {class_sid}/{}: {}x{} texel ({} КБ x2), {} за {:?}",
        model.sid,
        baked.width,
        baked.height,
        baked.width * baked.height * 8 / 1024,
        if cache_hit {
            "из кэша"
        } else {
            "бейк"
        },
        t0.elapsed(),
    );

    let Some((extent, padded_bytes)) = vat_upload_layout(baked.width, baked.height, texture_limit)
    else {
        warn!(
            "VAT {class_sid}/{}: {}x{} exceeds {texture_limit}x{texture_limit} capacity",
            model.sid, baked.width, baked.height
        );
        return None;
    };
    // Cache pixels remain frame-major; only the final GPU row may need padding.
    baked.pos_rgba16.resize(padded_bytes, 0);
    baked.nrm_rgba16.resize(padded_bytes, 0);
    let vat_pos = Image::new(
        extent,
        TextureDimension::D2,
        baked.pos_rgba16,
        TextureFormat::Rgba16Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    let vat_nrm = Image::new(
        extent,
        TextureDimension::D2,
        baked.nrm_rgba16,
        TextureFormat::Rgba16Float,
        RenderAssetUsages::RENDER_WORLD,
    );

    // Диффузка DXT5 из игры; нет/битая — белая заглушка (у неё альфа 1, и
    // масть красит её целиком там, где у материала поднят tfRGBA).
    let loaded = model.texture_path.as_ref().and_then(|path| {
        let bytes = std::fs::read(path)
            .map_err(|e| {
                warn!(
                    "{}: текстура {} не читается: {e}",
                    model.sid,
                    path.display()
                )
            })
            .ok()?;
        Image::from_buffer(
            &bytes,
            ImageType::Extension("dds"),
            CompressedImageFormats::all(),
            true,
            ImageSampler::Default,
            RenderAssetUsages::RENDER_WORLD,
        )
        .map_err(|e| {
            warn!(
                "{}: текстура {} не декодируется: {e}",
                model.sid,
                path.display()
            )
        })
        .ok()
    });

    // Меш: позиции кадра 0 (шейдер их не читает), uv, UV_1 = (номер вершины, число вершин).
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    let frame0: Vec<[f32; 3]> = model.frames[0]
        .iter()
        .map(|p| vat::to_world(*p, scale))
        .collect();
    let vids: Vec<[f32; 2]> = (0..model.vertex_count())
        .map(|i| [i as f32, baked.width as f32])
        .collect();
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, frame0);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, model.uvs.clone());
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, vids);
    mesh.insert_indices(Indices::U32(model.indices.clone()));

    Some(BakedPart {
        motion: None,
        variant: None,
        wheel: wheels::Mount::for_part(class_sid, &model.sid, scale),
        vat_pos,
        vat_nrm,
        diffuse: loaded.unwrap_or_default(),
        mesh,
        aabb: Aabb::from_min_max(Vec3::from(baked.min), Vec3::from(baked.max)),
        team_mask: model.team_mask,
        material: model.material,
    })
}

impl BakedPart {
    fn into_batch(
        self,
        meshes: &mut Assets<Mesh>,
        images: &mut Assets<Image>,
        buffers: &mut Assets<ShaderBuffer>,
        materials: &mut Assets<VatMaterial>,
    ) -> ClassBatch {
        let vat_pos = images.add(self.vat_pos);
        let vat_nrm = images.add(self.vat_nrm);
        let diffuse = images.add(self.diffuse);
        let data = vec![VatInstance::default(); BATCH_MIN_CAPACITY];
        let buffer = buffers.add(ShaderBuffer::from(data.clone()));
        // params.y — `custColor.a` оригинала: маска масти есть
        // только у материала `tfRGBA` (misc.script:5072).
        // Инструмент крестьянина (`peaaustools`), отладочный бокс
        // и стадия ксебеки помечены `tfDefault` — их части
        // остаются некрашеными, как в игре (`player-color.md`
        // §5.4). Решает ТОЛЬКО textureformat материала: своих
        // правил вроде «нет текстуры — крась целиком» не заводим,
        // оригинал их не знает.
        // Пелену тумана ставит [`sync_fog_veil`] в PostUpdate
        // этого же кадра — до извлечения в рендер-мир.
        let material = materials.add(VatMaterial {
            // refunit.mat:18. При отсутствии секции сохраняем двусторонний
            // запасной режим. Маска и имя текстуры не определяют отсечение.
            cull_back: self
                .material
                .is_some_and(|m| m.face_culling == importer::text::FaceCulling::Cull),
            vat_pos,
            vat_nrm,
            diffuse,
            instances: buffer.clone(),
            surface: VatSurface::new(self.material.as_ref(), self.team_mask),
            fog_mask: None,
            fog_params: Vec4::ZERO,
            // Тон тени сезона приезжает тем же ходом, что и
            // пелена, — [`sync_fog_veil`] в PostUpdate этого же
            // кадра; до неё материал держит летнее умолчание.
            shadow_tint: SUMMER_SHADOW,
        });
        ClassBatch {
            mesh: meshes.add(self.mesh),
            material,
            buffer,
            aabb: self.aabb,
            variant: self.variant,
            wheel: self.wheel,
            motion: self.motion,
            data,
            free: Vec::new(),
            next: 0,
            live: 0,
            gpu_len: BATCH_MIN_CAPACITY,
        }
    }
}

/// Разобранный класс — в кадр: `Assets::add` и запись в аниматор. Всё, что
/// здесь осталось, дешёвое; тяжёлое сделано в [`bake_class`].
#[allow(clippy::too_many_arguments)] // сборка GPU-ассетов трогает все хранилища
fn install_baked(
    b: BakedClass,
    game: &mut Game,
    vat: &mut VatRes,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
    buffers: &mut Assets<ShaderBuffer>,
    materials: &mut Assets<VatMaterial>,
) {
    if let Some(cycles) = b.cycles {
        game.anim.install_class(b.idx, cycles);
    }
    if let Some(states) = b.states {
        game.anim.install_states(b.idx, states);
    }
    let visual = match b.parts {
        None => ClassVisual::Failed,
        Some(parts) => {
            let parts: Vec<ClassBatch> = parts
                .into_iter()
                .map(|p| p.into_batch(meshes, images, buffers, materials))
                .collect();
            ClassVisual::Ready(Box::new(ClassParts { parts }))
        }
    };
    if let Some(slot) = vat.classes.get_mut(b.idx as usize) {
        *slot = visual;
        if let Some(ship) = b.ship {
            vat.ships.resize_with(vat.classes.len(), || None);
            let stages = ship
                .stages
                .into_iter()
                .map(|stage| ClassParts {
                    parts: stage
                        .into_iter()
                        .map(|part| part.into_batch(meshes, images, buffers, materials))
                        .collect(),
                })
                .collect();
            vat.ships[b.idx as usize] = Some(naval::Ship {
                stages,
                rocking: ship.rocking,
            });
        }
        if let Some((part, clip)) = b.wreck {
            vat.wrecks.resize_with(vat.classes.len(), || None);
            vat.wrecks[b.idx as usize] = Some(Box::new(Wreck {
                parts: ClassParts {
                    parts: vec![part.into_batch(meshes, images, buffers, materials)],
                },
                clip,
            }));
        }
    }
}

/// Заливка инстанс-буферов после всех писателей кадра (фазы меняются каждый
/// кадр — проще и дешевле лить целиком, чем диффать; замер в ADR-0010).
/// Рост ёмкости пересоздаёт буфер НОВЫМ хэндлом и переустанавливает его в
/// материал: bind group пересобирается штатно, ничего не протухает.
pub fn upload_instances(
    mut vat_res: ResMut<VatRes>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    mut materials: ResMut<Assets<VatMaterial>>,
    mut probe: ResMut<crate::perfprobe::FrameProbe>,
) {
    // Счётчики N-P2b: сколько инстансов уехало на GPU и сколькими батчами
    // (батч = свой материал, то есть отдельный вызов отрисовки).
    let probing = probe.on();
    let (mut instances, mut batches) = (0u32, 0u32);
    let VatRes {
        classes,
        wrecks,
        ships,
        ..
    } = &mut *vat_res;
    let live = classes.iter_mut().filter_map(|v| match v {
        ClassVisual::Ready(parts) => Some(parts.as_mut()),
        _ => None,
    });
    let stages = ships.iter_mut().flatten().flat_map(|ship| &mut ship.stages);
    for class_parts in live
        .chain(wrecks.iter_mut().flatten().map(|w| &mut w.parts))
        .chain(stages)
    {
        for batch in &mut class_parts.parts {
            // Класса нет на карте — его инстанс-буфер никто не читает, а
            // запись в него стоит пересоздания GPU-буфера и пересборки bind
            // group материала КАЖДЫЙ кадр. Пропускаем (замер §10.6).
            if !batch.is_live() {
                continue;
            }
            if probing {
                instances += batch.data.len() as u32;
                batches += 1;
            }
            if batch.data.len() > batch.gpu_len {
                let new_buffer = buffers.add(ShaderBuffer::from(batch.data.clone()));
                // Assets::get_mut в 0.19 отдаёт guard — биндить как mut.
                if let Some(mut mat) = materials.get_mut(&batch.material) {
                    mat.instances = new_buffer.clone();
                }
                buffers.remove(&batch.buffer);
                batch.buffer = new_buffer;
                batch.gpu_len = batch.data.len();
            } else if let Some(mut buf) = buffers.get_mut(&batch.buffer) {
                buf.set_data(batch.data.clone());
            }
        }
    }
    if probing {
        probe.instances = instances;
        probe.batches = batches;
    }
}

#[cfg(test)]
pub(crate) mod vat_views;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn vat_upload_wraps_large_frames_without_changing_logical_pixels() {
        for (verts, frames, limit, expected) in [
            (20149, 1, VAT_TEXTURE_LIMIT, (16384, 2)),
            (20149, 3, VAT_TEXTURE_LIMIT, (16384, 4)),
            (16384, 2, VAT_TEXTURE_LIMIT, (16384, 2)),
            (300, 5, VAT_TEXTURE_LIMIT, (300, 5)),
            (300, 25, 512, (300, 25)),
            (3, 600, 512, (512, 4)),
        ] {
            let (extent, bytes) = vat_upload_layout(verts, frames, limit).unwrap();
            assert_eq!((extent.width, extent.height), expected);
            let mut data: Vec<u8> = (0..u64::from(verts) * u64::from(frames))
                .flat_map(u64::to_le_bytes)
                .collect();
            let original_len = data.len();
            data.resize(bytes, 0);
            for row in 0..frames {
                for vid in 0..verts {
                    let index = row * verts + vid;
                    // Same coordinate mapping as both vertex shaders.
                    let (x, y) = if verts == extent.width {
                        (vid, row)
                    } else {
                        (index % extent.width, index / extent.width)
                    };
                    assert!(x < extent.width && y < extent.height);
                    let byte = ((y * extent.width + x) * 8) as usize;
                    assert_eq!(&data[byte..byte + 8], &u64::from(index).to_le_bytes());
                }
            }
            assert!(data[original_len..].iter().all(|&b| b == 0));
        }
        assert!(vat_upload_layout(513, 512, 512).is_none());
        assert!(vat_upload_layout(512, 513, 512).is_none());
        assert!(vat_upload_layout(0, 1, 512).is_none());
    }

    #[test]
    fn blend_vat_body_and_shadow_have_the_same_frame_pairs_and_weights() {
        assert_eq!(std::mem::size_of::<VatInstance>(), 32);
        // Одинаковая выборка позиций в обоих проходах, включая границу цикла.
        let position = |src: &str| {
            src.split_once("let base_row =")
                .unwrap()
                .1
                .split_once("let world_from_local =")
                .unwrap()
                .0
                .lines()
                .map(str::trim)
                .filter(|s| {
                    !s.is_empty()
                        && !s.starts_with("//")
                        && !s.contains("nrm")
                        && !s.contains("mixed")
                })
                .collect::<String>()
        };
        let body = include_str!("vat.wgsl");
        let shadow = include_str!("vat_prepass.wgsl");
        let coord = |src: &'static str| {
            src.split_once("fn vat_coord")
                .unwrap()
                .1
                .split_once("@vertex")
                .unwrap()
                .0
        };
        assert_eq!(coord(body), coord(shadow));
        assert_eq!(position(body), position(shadow));
        assert!(body.contains("pos_local = mix(pos_local, p, old.z)"));
        assert!(body.contains("let mixed = mix(nrm_local, n, old.z)"));
        assert!(body.contains("normalize((world_from_local * vec4<f32>(nrm_local"));
    }

    /// Батч без GPU-ассетов — для проверок распределителя слотов.
    pub(crate) fn bare_batch(variant: Option<u32>) -> ClassBatch {
        ClassBatch {
            mesh: Handle::default(),
            material: Handle::default(),
            buffer: Handle::default(),
            aabb: Aabb::from_min_max(Vec3::ZERO, Vec3::ONE),
            variant,
            wheel: None,
            motion: None,
            data: vec![VatInstance::default(); BATCH_MIN_CAPACITY],
            free: Vec::new(),
            next: 0,
            live: 0,
            gpu_len: BATCH_MIN_CAPACITY,
        }
    }

    #[test]
    fn sync_corpses_spawns_updates_and_releases_the_wreck_mesh() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let mut game = Game::new();
        let mut vat = VatRes::default();
        vat.classes.push(ClassVisual::Pending);
        let mut meshes = Assets::default();
        install_baked(
            bake_class(&dir, "cannon", 0, &load_shared(&dir, VAT_TEXTURE_LIMIT)),
            &mut game,
            &mut vat,
            &mut meshes,
            &mut Assets::default(),
            &mut Assets::default(),
            &mut Assets::default(),
        );
        let wreck_mesh = vat.wrecks[0].as_ref().unwrap().parts.parts[0].mesh.clone();
        assert_ne!(wreck_mesh, vat.parts_mut(0).unwrap().parts[0].mesh);
        let mut world = sim::World::new(1, sim::Map::open(32, 32), sim::scenario::m1_classes());
        world.spawn(
            0,
            0,
            sim::V2::new(sim::Fx::from_num(10), sim::Fx::from_num(10)),
        );
        let mut snap = client::logic::view_units(&world);
        game.interp.resync(snap.clone());
        snap[0].alive = false;
        game.interp.push(snap);
        let mut app = App::new();
        app.insert_resource(game)
            .insert_resource(vat)
            .insert_resource(meshes)
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<crate::scene::SceneRes>()
            .init_resource::<crate::scene::ReliefRes>()
            .init_resource::<crate::fow::FowRes>()
            .add_systems(Update, crate::scene::sync_corpses);
        app.update();
        let mut query = app.world_mut().query::<&Mesh3d>();
        assert_eq!(query.single(app.world()).unwrap().0, wreck_mesh);
        let batch = |app: &App| {
            let vat = app.world().resource::<VatRes>();
            let part = &vat.wrecks[0].as_ref().unwrap().parts.parts[0];
            (part.is_live(), part.data[0])
        };
        assert_eq!(batch(&app).1[0][2], 0.);
        app.world_mut()
            .resource_mut::<Game>()
            .interp
            .age_corpses(2.);
        app.update();
        assert_eq!(batch(&app).1[0][2], 32.);
        assert_eq!(batch(&app).1[1], [0.; 4]);
        assert!(batch(&app).0);
        app.world_mut()
            .resource_mut::<Game>()
            .interp
            .age_corpses(client::logic::interp::CORPSE_FADE_SECS);
        app.update();
        assert!(query.iter(app.world()).next().is_none());
        assert!(!batch(&app).0);
    }

    #[test]
    fn wreck_slots_do_not_overwrite_or_release_live_instances() {
        let parts = || ClassParts {
            parts: vec![bare_batch(None)],
        };
        let mut vat = VatRes {
            classes: vec![
                ClassVisual::Ready(Box::new(parts())),
                ClassVisual::Ready(Box::new(parts())),
            ],
            wrecks: vec![
                Some(Box::new(Wreck {
                    parts: parts(),
                    clip: None,
                })),
                None,
            ],
            ..Default::default()
        };
        let live = vat.parts_mut(0).unwrap().alloc();
        let wreck = vat.corpse_parts_mut(0).unwrap().alloc();
        assert_eq!(live, wreck);
        let pose = [[1.; 4]; 2];
        let dead = vat.corpse_parts_mut(0).unwrap();
        dead.write(wreck, pose);
        assert_eq!(dead.parts[0].data[wreck as usize], pose);
        dead.release(wreck);
        let unit = &vat.parts_mut(0).unwrap().parts[0];
        assert_ne!(unit.data[live as usize], pose);
        assert!(unit.is_live());
        let slot = vat.corpse_parts_mut(1).unwrap().alloc();
        assert!(vat.parts_mut(1).unwrap().parts[0].is_live());
        vat.corpse_parts_mut(1).unwrap().release(slot);
        assert!(!vat.parts_mut(1).unwrap().parts[0].is_live());
    }

    /// Кавалерийский композит: конь идёт КАДР В КАДР со всадником
    /// (`FrameAnimationSynchronizeOption = fasoInherited`, `refunit.prop:221-229`;
    /// `docs/spec/cav-composite.md` §4.5 — у ребёнка нет ни своего `.aaf`, ни
    /// своего режима, а `FrameAnimationSwitchChildren = True` у родителя
    /// переключает ему и цикл).
    ///
    /// У нас это обеспечено конструкцией: обе части делят ОДИН слот
    /// инстанс-буфера, и `write` кладёт в них один и тот же инстанс
    /// `(строка цикла, длина, фаза, цвет)`. Тест держит именно этот инвариант —
    /// разъехаться слоты не имеют права ни после release, ни после роста.
    #[test]
    fn cavalry_child_plays_the_riders_frame() {
        let mut pair = ClassParts {
            parts: vec![bare_batch(None), bare_batch(None)],
        };
        let (a, b, c) = (pair.alloc(), pair.alloc(), pair.alloc());
        assert_eq!((a, b, c), (0, 1, 2));
        // Три всадника в разных фазах цикла ходьбы.
        for (slot, phase) in [(a, 0.0), (b, 7.5), (c, 19.25)] {
            pair.write(slot, [[12.0, 24.0, phase, 3.0], [5., 6., 0.5, 0.]]);
        }
        for slot in [a, b, c] {
            let rider = pair.parts[0].data[slot as usize];
            let horse = pair.parts[1].data[slot as usize];
            assert_eq!(rider, horse, "конь обязан быть в кадре всадника");
        }
        // Смерть среднего: слот освобождается у ОБЕИХ частей одинаково —
        // иначе следующий всадник получил бы чужого коня.
        pair.release(b);
        assert_eq!(pair.parts[0].free, pair.parts[1].free);
        assert_eq!(
            pair.parts[1].data[b as usize],
            VatInstance::default(),
            "конь тоже снят"
        );
        let d = pair.alloc();
        assert_eq!(d, b, "слот переиспользован");
        pair.write(d, [[30.0, 10.0, 1.5, 5.0], [0.; 4]]);
        assert_eq!(
            pair.parts[0].data[d as usize],
            pair.parts[1].data[d as usize]
        );
    }

    /// Рост батча за пределы стартовой ёмкости не рассинхронизирует части:
    /// 65-й кирасир получает один и тот же слот у всадника и у коня.
    #[test]
    fn cavalry_parts_stay_in_lockstep_when_the_batch_grows() {
        let mut pair = ClassParts {
            parts: vec![bare_batch(None), bare_batch(None)],
        };
        let mut last = 0;
        for _ in 0..BATCH_MIN_CAPACITY + 1 {
            last = pair.alloc();
        }
        assert_eq!(last as usize, BATCH_MIN_CAPACITY);
        assert_eq!(
            pair.parts[0].data.len(),
            pair.parts[1].data.len(),
            "ёмкости частей разъехались"
        );
        pair.write(last, [[1.0, 2.0, 3.0, 4.0], [0.; 4]]);
        assert_eq!(
            pair.parts[1].data[last as usize],
            [[1.0, 2.0, 3.0, 4.0], [0.; 4]],
            "конь 65-го всадника"
        );
    }

    /// Литералы `vec3<f32>(r, g, b)` между маркерами палитры в `vat.wgsl`.
    fn wgsl_palette() -> Vec<[f32; 3]> {
        let src = include_str!("vat.wgsl");
        let body = src
            .split_once("// НАЧАЛО ПАЛИТРЫ")
            .expect("маркер начала палитры")
            .1
            .split_once("// КОНЕЦ ПАЛИТРЫ")
            .expect("маркер конца палитры")
            .0;
        body.lines()
            .filter_map(|l| {
                let args = l.trim().strip_prefix("vec3<f32>(")?;
                let args = args.split(')').next()?;
                let v: Vec<f32> = args
                    .split(',')
                    .map(|p| p.trim().parse::<f32>().expect("число палитры"))
                    .collect();
                Some([v[0], v[1], v[2]])
            })
            .collect()
    }

    /// Палитра шейдера юнитов = `gKeyColor` (`playercolor::key_color`).
    /// Таблица живёт в двух местах (Rust — для лобби и зданий, WGSL — для
    /// толпы), и разъехаться они не имеют права.
    #[test]
    fn wgsl_palette_matches_key_color() {
        let palette = wgsl_palette();
        assert_eq!(
            palette.len(),
            playercolor::MAX_COLOR_COUNT as usize,
            "в vat.wgsl должно быть 13 цветов"
        );
        for (i, got) in palette.iter().enumerate() {
            let want = playercolor::key_color(i as u8);
            for k in 0..3 {
                assert!(
                    (got[k] - want[k]).abs() < 1e-6,
                    "цвет {i}, канал {k}: шейдер {} против таблицы {}",
                    got[k],
                    want[k]
                );
            }
        }
    }

    /// Две палитры не перепутаны (`player-color.md` §12 п. 2): точка миникарты
    /// игрока 0 — интерфейсный `#CE0807`, мундир — модельный `0.7396,0,0`.
    #[test]
    fn interface_palette_is_not_the_model_palette() {
        let ui = crate::minimap::palette_color(0);
        assert_eq!(ui, (0xCE, 0x08, 0x07), "миникарта — палитра интерфейса");
        let model = playercolor::key_color(0);
        assert!((model[0] - 0.7396).abs() < 1e-4);
        assert_ne!(
            (model[0] * 255.0).round() as u8,
            ui.0,
            "модельный красный темнее интерфейсного — таблицы разные"
        );
    }

    /// Маска красит только по альфе (§12 п. 5): формула шейдера, посчитанная
    /// на CPU. Тексель с `a = 0` не меняется, с `a = 1` — умножается на цвет.
    /// Пространство здесь не важно — проверяются края `t = 0` и `t = 1`, где
    /// mix вырождается; за пространство отвечает `gamma_mix_keeps_palette_ratios`.
    #[test]
    fn mask_multiplies_only_where_alpha_is_set() {
        let cust = playercolor::key_color(0);
        let mix = |base: [f32; 3], a: f32, mask: f32| {
            let t = a * mask;
            [
                base[0] * (1.0 - t) + cust[0] * base[0] * t,
                base[1] * (1.0 - t) + cust[1] * base[1] * t,
                base[2] * (1.0 - t) + cust[2] * base[2] * t,
            ]
        };
        let grey = [0.5, 0.5, 0.5];
        assert_eq!(mix(grey, 0.0, 1.0), grey, "вне маски тексель не тронут");
        let painted = mix(grey, 1.0, 1.0);
        assert!((painted[0] - 0.5 * cust[0]).abs() < 1e-6);
        assert!(painted[1].abs() < 1e-6, "зелёный канал красного цвета — 0");
        // Материал без маски (`tfDefault`, params.y = 0) — не красится вовсе.
        assert_eq!(mix(grey, 1.0, 0.0), grey);
    }

    /// Маска пелены обязана доехать до ВСЕХ трёх материалов — и до тех, что
    /// родились ПОЗЖЕ прихода карты (новый класс юнита, новый цвет владельца,
    /// новая текстура здания). Материал без маски рисуется незатемнённым, то
    /// есть чужое здание светилось бы сквозь туман: это и проверяется.
    #[test]
    fn the_mask_reaches_every_veiled_material() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<Image>()
            .init_asset::<StandardMaterial>()
            .init_asset::<TintedMaterial>()
            .init_asset::<VatMaterial>()
            .init_asset::<FoggedMaterial>();
        app.insert_resource(FogVeilRes {
            // Хэндл-заглушка: система смотрит на его ИДЕНТИЧНОСТЬ, а сама
            // картинка нужна только видеокарте.
            mask: Some(Handle::default()),
            extent: Vec2::new(256.0, 192.0),
            enabled: true,
            winter: false,
        });
        app.add_systems(
            Update,
            (
                sync_fog_veil::<TintedMaterial>,
                sync_fog_veil::<VatMaterial>,
                sync_fog_veil::<FoggedMaterial>,
            ),
        );
        let tinted = app
            .world_mut()
            .resource_mut::<Assets<TintedMaterial>>()
            .add(TintedMaterial {
                base: StandardMaterial::default(),
                extension: TeamTint::new(0, true),
            });
        app.update();
        let want = Vec4::new(256.0, 192.0, 1.0, 0.0);
        assert_eq!(
            app.world()
                .resource::<Assets<TintedMaterial>>()
                .get(&tinted)
                .expect("материал здания")
                .extension
                .fog_params,
            want,
            "здание осталось без маски — светилось бы сквозь туман"
        );
        // Класс юнита разбирается асинхронно и приходит на свет ПОЗЖЕ карты.
        let vat = app
            .world_mut()
            .resource_mut::<Assets<VatMaterial>>()
            .add(VatMaterial {
                cull_back: false,
                vat_pos: Handle::default(),
                vat_nrm: Handle::default(),
                diffuse: Handle::default(),
                instances: Handle::default(),
                surface: VatSurface::new(None, false),
                fog_mask: None,
                fog_params: Vec4::ZERO,
                shadow_tint: SUMMER_SHADOW,
            });
        app.update();
        let mats = app.world().resource::<Assets<VatMaterial>>();
        let m = mats.get(&vat).expect("материал юнита");
        assert_eq!(m.fog_params, want, "юнит родился без маски");
        assert!(m.fog_mask.is_some(), "юниту не досталась сама текстура");
    }

    /// Тело блока «ПЕЛЕНА» шейдера без комментариев и пустых строк.
    fn veil_block(src: &str) -> Vec<String> {
        src.split_once("// НАЧАЛО ПЕЛЕНЫ")
            .expect("маркер начала пелены")
            .1
            .split_once("// КОНЕЦ ПЕЛЕНЫ")
            .expect("маркер конца пелены")
            .0
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty() && !l.starts_with("//"))
            .collect()
    }

    /// Туман гасит объект ОДНОЙ И ТОЙ ЖЕ выборкой во всех трёх шейдерах:
    /// окружение, здания, юниты. Разъедься они — граница тумана поехала бы по
    /// дереву иначе, чем по стоящему рядом солдату, а у оригинала это одна
    /// поверхность поверх сцены (`docs/spec/fog-of-war.md` §6.2).
    #[test]
    fn three_shaders_share_the_fog_veil() {
        let env = include_str!("fog_veil.wgsl");
        let building = include_str!("team_tint.wgsl");
        let unit = include_str!("vat.wgsl");
        assert_eq!(
            veil_block(env),
            veil_block(building),
            "окружение против зданий"
        );
        assert_eq!(veil_block(env), veil_block(unit), "окружение против юнитов");
        // Затемнение обязано доходить до применения, а не оставаться функцией.
        for (name, src) in [
            ("fog_veil.wgsl", env),
            ("team_tint.wgsl", building),
            ("vat.wgsl", unit),
        ] {
            let frag = src.split_once("@fragment").expect("фрагментник").1;
            assert!(
                frag.contains("fog_darkness("),
                "{name}: пелена не применяется во фрагменте"
            );
            assert!(
                frag.contains("1.0 - dark"),
                "{name}: результат должен гаситься как color*(1-a) — так гасит землю полотно пелены"
            );
        }
    }

    /// Материал, созданный ДО прихода карты, тумана не применяет: у пустого
    /// биндинга Bevy подставляет белую текстуру, то есть альфу 1 — сплошную
    /// черноту на весь объект.
    #[test]
    fn veil_without_a_mask_is_switched_off() {
        let res = FogVeilRes::default();
        assert_eq!(res.veil().params.z, 0.0);
        let mut m = TintedMaterial {
            base: StandardMaterial::default(),
            extension: TeamTint::new(0, true),
        };
        m.set_veil(&res.veil());
        assert_eq!(m.extension.fog_params.z, 0.0);
        let with = FogVeilRes {
            mask: Some(Handle::default()),
            extent: Vec2::new(256.0, 256.0),
            enabled: true,
            winter: false,
        };
        assert_eq!(with.veil().params, Vec4::new(256.0, 256.0, 1.0, 0.0));
        // Ctrl+F: маска на месте и по-прежнему тёмная, но гасить ею нечего.
        let off = FogVeilRes {
            enabled: false,
            ..with
        };
        assert_eq!(off.veil().params.z, 0.0);
    }

    /// Тело блока «ГАММА» шейдера без комментариев и пустых строк.
    fn gamma_block(src: &str) -> Vec<String> {
        src.split_once("// НАЧАЛО ГАММЫ")
            .expect("маркер начала гаммы")
            .1
            .split_once("// КОНЕЦ ГАММЫ")
            .expect("маркер конца гаммы")
            .0
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty() && !l.starts_with("//"))
            .collect()
    }

    /// Масть множится в ГАММЕ, и одинаково у юнитов и у зданий.
    ///
    /// Оригинал держит диффузку в `tfRGBA` (= `GL_RGBA`), поэтому `texture2D`
    /// отдаёт сырой 8-битный гамма-байт и `mix` идёт по нему. Наша DDS грузится
    /// как `*Srgb` и приезжает линеаризованной — значит перед формулой нужно
    /// вернуться в гамму. Код перевода живёт в двух шейдерах и обязан
    /// совпадать построчно.
    #[test]
    fn both_shaders_tint_in_gamma_space() {
        let unit = include_str!("vat.wgsl");
        let building = include_str!("team_tint.wgsl");
        let env = include_str!("fog_veil.wgsl");
        assert_eq!(
            gamma_block(unit),
            gamma_block(building),
            "перевод в гамму разъехался между шейдером юнитов и шейдером зданий"
        );
        // Окружение масти не носит (у `def.ppl.smx9.frag` нет `custColor`),
        // поэтому у него из блока только сама кривая — до `apply_tint`. Свет
        // классов `Default`/`None` считается по тому же сырому гамма-байту
        // (`def.ppl.smx9.frag:25-27`), и кривая обязана быть той же самой.
        let curve = |src: &str| {
            gamma_block(src)
                .into_iter()
                .take_while(|l| !l.contains("fn apply_tint"))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            curve(unit),
            curve(env),
            "перевод в гамму разъехался между шейдером юнитов и шейдером окружения"
        );
        assert!(
            gamma_block(unit).iter().any(|l| l.contains("1.055"))
                && gamma_block(unit).iter().any(|l| l.contains("12.92")),
            "кривая должна быть стандартной sRGB"
        );
        for (name, src) in [("vat.wgsl", unit), ("team_tint.wgsl", building)] {
            let frag = src.split_once("@fragment").expect("фрагментник").1;
            assert!(
                frag.contains("apply_tint("),
                "{name}: масть кладётся мимо apply_tint — снова линейное пространство?"
            );
        }
    }

    /// Числовое следствие §10.2: у покрашенного СЕРОГО текселя доли каналов в
    /// кадре равны долям `gKeyColor`. В линейном пространстве они уезжают —
    /// именно это ловил судья на синем мундире (0.335:0.702 вместо
    /// 0.078:0.443).
    #[test]
    fn gamma_mix_keeps_palette_ratios() {
        let encode = |c: f32| {
            if c <= 0.003_130_8 {
                c * 12.92
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            }
        };
        let decode = |c: f32| {
            if c <= 0.040_45 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let cust = playercolor::key_color(1); // синий
        let want = [
            cust[0] / cust[2],
            cust[1] / cust[2],
            1.0, // доли к максимальному каналу — то, что мерит судья
        ];
        // серый тексель мундира: 8-битная гамма 0.6 (у художников он серый —
        // §5.3), textureSample отдаёт его линеаризованным
        let texel = decode(0.6);
        let in_gamma: Vec<f32> = (0..3)
            .map(|k| {
                let g = encode(texel);
                decode(g * (1.0 - 1.0) + cust[k] * g * 1.0)
            })
            .collect();
        // обратно в 8-битный кадр — там и меряются доли
        let shot: Vec<f32> = in_gamma.iter().map(|c| encode(*c)).collect();
        for k in 0..3 {
            let got = shot[k] / shot[2];
            assert!(
                (got - want[k]).abs() < 1e-5,
                "канал {k}: доля {got} против палитры {}",
                want[k]
            );
        }
        // А тот же mix в ЛИНЕЙНОМ пространстве даёт на этом же текселе долю
        // ~0.28 вместо 0.078 — промах судьи (он мерил 0.335 на живом кадре,
        // где ещё тонмаппинг). Держим разницу, иначе тест ничего не стережёт.
        let linear: Vec<f32> = (0..3).map(|k| encode(cust[k] * texel)).collect();
        let wrong = linear[0] / linear[2];
        assert!(
            wrong - want[0] > 0.15,
            "линейный mix обязан промахиваться мимо палитры: {wrong} против {}",
            want[0]
        );
    }

    /// Альфа диффузки — вся суть маски, поэтому DDS обязан доехать до GPU в
    /// формате С АЛЬФОЙ (§10.2): DXT5/BC3 не переупаковывается в BC1, а sRGB
    /// трогает только цвет. Пропускается без копии игры.
    #[test]
    fn game_dds_keeps_its_alpha_channel() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        for rel in [
            r"data\materials\units\pikeman.dds",
            r"data\materials\buildings\aus\auscen.dds",
        ] {
            let bytes = std::fs::read(dir.join(rel)).expect("текстура игры");
            let img = Image::from_buffer(
                &bytes,
                ImageType::Extension("dds"),
                CompressedImageFormats::all(),
                true,
                ImageSampler::Default,
                RenderAssetUsages::RENDER_WORLD,
            )
            .expect("декодирование dds");
            assert_eq!(
                img.texture_descriptor.format,
                TextureFormat::Bc3RgbaUnormSrgb,
                "{rel}: маска масти живёт в альфе — формат обязан быть BC3"
            );
        }
    }

    /// Альфы 4×4-блока BC3 (первые 8 байт блока): два конца и 16 трёхбитных
    /// индексов. Цвет для этой проверки не нужен — только маска.
    fn bc3_block_alpha(block: &[u8]) -> [u8; 16] {
        let (a0, a1) = (block[0], block[1]);
        let mut palette = [0u8; 8];
        palette[0] = a0;
        palette[1] = a1;
        if a0 > a1 {
            for (i, p) in palette.iter_mut().enumerate().take(8).skip(2) {
                let k = (i - 1) as u16;
                *p = (((8 - k) * u16::from(a0) + k * u16::from(a1)) / 7) as u8;
            }
        } else {
            for (i, p) in palette.iter_mut().enumerate().take(6).skip(2) {
                let k = (i - 1) as u16;
                *p = (((6 - k) * u16::from(a0) + k * u16::from(a1)) / 5) as u8;
            }
            palette[6] = 0;
            palette[7] = 255;
        }
        let bits = u64::from_le_bytes([
            block[2], block[3], block[4], block[5], block[6], block[7], 0, 0,
        ]);
        let mut out = [0u8; 16];
        for (i, o) in out.iter_mut().enumerate() {
            *o = palette[((bits >> (3 * i)) & 7) as usize];
        }
        out
    }

    /// Цвета 4×4-блока BC3 (байты 8..16): BC1 без «прозрачного» режима.
    /// Значения — 8-битная ГАММА, ровно то, что оригинал подаёт в mix масти.
    fn bc3_block_rgb(block: &[u8]) -> [[u8; 3]; 16] {
        let unpack = |c: u16| {
            [
                (((c >> 11) & 31) as u32 * 255 / 31) as u8,
                (((c >> 5) & 63) as u32 * 255 / 63) as u8,
                ((c & 31) as u32 * 255 / 31) as u8,
            ]
        };
        let c0 = unpack(u16::from_le_bytes([block[8], block[9]]));
        let c1 = unpack(u16::from_le_bytes([block[10], block[11]]));
        let mut palette = [[0u8; 3]; 4];
        palette[0] = c0;
        palette[1] = c1;
        for k in 0..3 {
            palette[2][k] = ((2 * u16::from(c0[k]) + u16::from(c1[k])) / 3) as u8;
            palette[3][k] = ((u16::from(c0[k]) + 2 * u16::from(c1[k])) / 3) as u8;
        }
        let bits = u32::from_le_bytes([block[12], block[13], block[14], block[15]]);
        let mut out = [[0u8; 3]; 16];
        for (i, o) in out.iter_mut().enumerate() {
            *o = palette[((bits >> (2 * i)) & 3) as usize];
        }
        out
    }

    /// Доля текселей с альфой ≥ 250 («маска целиком») и доля размытых
    /// (20..250 — маска, смешанная соседями) на каждом уровне мипов BC3.
    fn mask_share_per_mip(img: &Image) -> Vec<(f32, f32)> {
        let data = img.data.as_ref().expect("данные текстуры");
        let size = img.texture_descriptor.size;
        let mips = img.texture_descriptor.mip_level_count;
        let mut offset = 0usize;
        let mut out = Vec::new();
        for level in 0..mips {
            let w = (size.width >> level).max(1);
            let h = (size.height >> level).max(1);
            let (bw, bh) = (w.div_ceil(4) as usize, h.div_ceil(4) as usize);
            let len = bw * bh * 16;
            let (mut full, mut blurred) = (0usize, 0usize);
            for b in 0..bw * bh {
                let block = &data[offset + b * 16..offset + b * 16 + 16];
                for a in bc3_block_alpha(block) {
                    if a >= 250 {
                        full += 1;
                    } else if a >= 20 {
                        blurred += 1;
                    }
                }
            }
            let total = (bw * bh * 16) as f32;
            out.push((full as f32 / total, blurred as f32 / total));
            offset += len;
        }
        out
    }

    /// Два факта о маске, взятые из САМОЙ ТЕКСТУРЫ ИГРЫ.
    ///
    /// 1. Тексели под маской СЕРЫЕ (§5.3): среднее 139,139,139, «не серых»
    ///    0.3%. Значит домножение на `gKeyColor` обязано давать чистый цвет,
    ///    и доли каналов покрашенной области = доли палитры.
    /// 2. Маска почти бинарна на ближних мипах и РАЗМЫВАЕТСЯ на дальних: с
    ///    мипа 6 размытых текселей уже 8.7 на один полный. Отсюда
    ///    «недокрашенная» тонкая лента под кровлей на общем плане: её тексели
    ///    усредняются с соседями. Чинить это у себя нельзя — `auscen.dds`
    ///    приезжает с ГОТОВОЙ цепочкой из 12 мипов внутри файла, а
    ///    `refbuilding.mat` велит движку брать именно её
    ///    (`minfilter = miLinearMipmapLinear`, `IgnoreDDSDetailLevel = False`):
    ///    оригинал сэмплит ровно те же усреднённые альфы.
    ///
    /// Пропускается без копии игры.
    #[test]
    fn game_mask_texels_are_grey_and_blur_with_mips() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let bytes =
            std::fs::read(dir.join(r"data\materials\buildings\aus\auscen.dds")).expect("текстура");
        let img = Image::from_buffer(
            &bytes,
            ImageType::Extension("dds"),
            CompressedImageFormats::all(),
            true,
            ImageSampler::Default,
            RenderAssetUsages::RENDER_WORLD,
        )
        .expect("декодирование dds");
        assert!(
            img.texture_descriptor.mip_level_count > 1,
            "мипы лежат в самом файле игры — их и сэмплит оригинал"
        );
        let share = mask_share_per_mip(&img);
        for (level, (full, blurred)) in share.iter().enumerate() {
            let size = 2048u32 >> level;
            println!(
                "auscen.dds мип {level} ({size}²): маска целиком {:.3}%, размыта {:.3}%, размытых на одну полную {:.2}",
                full * 100.0,
                blurred * 100.0,
                blurred / full.max(f32::EPSILON)
            );
        }
        // Что за тексели под маской: §5.3 спеки говорит «серые», и от этого
        // зависит, может ли покрашенная область вообще дать чистый цвет.
        let data = img.data.as_ref().expect("данные текстуры");
        let blocks = (2048usize / 4) * (2048usize / 4);
        let (mut n, mut sum) = (0usize, [0u64; 3]);
        let mut warm = 0usize;
        for b in 0..blocks {
            let block = &data[b * 16..b * 16 + 16];
            let a = bc3_block_alpha(block);
            let rgb = bc3_block_rgb(block);
            for i in 0..16 {
                if a[i] < 250 {
                    continue;
                }
                n += 1;
                for k in 0..3 {
                    sum[k] += u64::from(rgb[i][k]);
                }
                let mx = rgb[i].iter().copied().max().unwrap_or(0);
                let mn = rgb[i].iter().copied().min().unwrap_or(0);
                if u32::from(mx) - u32::from(mn) > u32::from(mx) / 4 {
                    warm += 1;
                }
            }
        }
        let mean = sum.map(|s| s as f64 / n.max(1) as f64);
        println!(
            "auscen.dds мип 0: текселей под маской {n}, средний RGB {:.1},{:.1},{:.1}, «не серых» (разброс > 25%) {:.1}%",
            mean[0],
            mean[1],
            mean[2],
            100.0 * warm as f64 / n.max(1) as f64
        );
        assert!(n > 10_000, "маска занимает заметную часть текстуры: {n}");
        for k in 0..3 {
            assert!(
                (mean[k] - mean[(k + 1) % 3]).abs() < 2.0,
                "тексели под маской обязаны быть серыми (§5.3): {mean:?}"
            );
        }
        assert!(
            100.0 * warm as f64 / (n as f64) < 5.0,
            "серых текселей под маской должно быть подавляющее большинство"
        );
        // Ближний мип почти бинарен, дальний — размыт: тонкая лента
        // растворяется первой, и ровно это видно на общем плане.
        assert!(
            share[0].1 < share[0].0 * 0.05,
            "на мипе 0 маска почти бинарна: {:?}",
            share[0]
        );
        assert!(
            share[6].1 > share[6].0 * 3.0,
            "к мипу 6 маска обязана размыться — иначе объяснение ленты неверно: {:?}",
            share[6]
        );
    }

    /// Ключ призрака постройки (`docs/spec/build-ghost.md` §4.6, чек-лист §12
    /// п. 4): выходная альфа фрагмента — КОНСТАНТА uniform'а, а не альфа
    /// диффузки. Ровно так устроен `build.frag:24` оригинала, и только поэтому
    /// у призрака можно включить `bmTransparency`, не потеряв модель: альфа
    /// .dds остаётся маской масти и в блендинг не попадает.
    #[test]
    fn ghost_alpha_is_a_uniform_not_the_texture_alpha() {
        let src = include_str!("team_tint.wgsl");
        let frag = src.split_once("@fragment").expect("фрагментник").1;
        assert!(
            frag.contains("out.color = vec4<f32>(out.color.rgb * ghost.x, ghost.x);"),
            "выходная альфа обязана браться из uniform'а ghost.x (build.frag:24)"
        );
        // «Свет запрета» — слагаемое sceneColor, а не заливка поверх кадра:
        // он входит в ambient и потому УМНОЖАЕТСЯ на текстуру (build.frag:15,
        // 22; `build-ghost.md` §4.6 — `tex0*(0.8,0,0 + ambient + diffuse)`).
        assert!(
            frag.contains("let ambient = material_ambient + ghost.yzw;"),
            "эмиссия призрака обязана сидеть в ambient, а не поверх результата"
        );
        assert!(
            frag.contains("pbr_input.material.base_color.a * cust_color.a"),
            "альфа диффузки остаётся МАСКОЙ МАСТИ (build.frag:20)"
        );
        assert!(
            !frag.contains("out.color.a = pbr_input"),
            "прозрачность из текстуры брать нельзя — там маска"
        );
    }

    /// Призрак отличается от построенного здания РОВНО двумя числами: альфой и
    /// «светом запрета» (`UseColor = False`, `UseDiffuse = False` —
    /// `unit.script:6738-6739, 6783`). Масть и текстура те же.
    #[test]
    fn ghost_keeps_the_team_color_of_the_solid_building() {
        let solid = TeamTint::new(0, true);
        assert_eq!(
            solid.ghost,
            Vec4::new(1.0, 0.0, 0.0, 0.0),
            "здание непрозрачно"
        );
        let ghost = TeamTint::ghost(0, true, 0.35, Vec3::new(0.8, 0.0, 0.0));
        assert_eq!(ghost.cust_color, solid.cust_color, "масть у призрака та же");
        assert_eq!(ghost.ghost, Vec4::new(0.35, 0.8, 0.0, 0.0));
    }

    /// `TeamTint` повторяет три следствия `_misc_ApplyKeyColorRecursiveChild`:
    /// цвет вне диапазона не применяется, `a` поднимается только у материала с
    /// маской, значения — из `gKeyColor`.
    #[test]
    fn team_tint_repeats_apply_key_color() {
        let red = TeamTint::new(0, true);
        assert!((red.cust_color.x - 0.7396).abs() < 1e-4);
        assert_eq!(red.cust_color.w, 1.0);
        assert_eq!(TeamTint::new(0, false).cust_color.w, 0.0, "tfDefault → a=0");
        assert_eq!(
            TeamTint::new(13, true).cust_color,
            Vec4::ZERO,
            "цвет вне 0..12 — uniform остаётся дефолтным (0,0,0,0)"
        );
    }

    /// Значение скалярной константы `const ИМЯ: f32 = X;` из шейдера.
    fn wgsl_const(src: &str, name: &str) -> f64 {
        let head = format!("const {name}: f32 = ");
        let tail = src
            .split_once(head.as_str())
            .unwrap_or_else(|| panic!("в шейдере нет {name}"))
            .1;
        let body = tail.split_once(';').expect("точка с запятой").0.trim();
        // Допускаем и запись выражением вида `1.0 / 512.0`.
        match body.split_once('/') {
            Some((a, b)) => {
                a.trim().parse::<f64>().expect("числитель")
                    / b.trim().parse::<f64>().expect("знаменатель")
            }
            None => body.parse::<f64>().expect("число"),
        }
    }

    /// N-C122: примесь толщи использует цвета глади и её тень. Проверяем
    /// входы обеих частей по константам, которые получит GPU.
    #[test]
    fn water_color_endpoints_and_surface_weights() {
        let src = include_str!("water.wgsl");
        let shallow = wgsl_vec3(src, "WATERCOLOR");
        let deep = wgsl_vec3(src, "WATERCOLOR2");
        assert_eq!(shallow, [0.1, 0.24, 0.24]);
        assert_eq!(deep, [0.0, 0.025, 0.05]);
        let shadow = f64::from(shadow_tint(false).x) * wgsl_const(src, "WATER_SHADOW_GAIN");
        assert!((shadow - 0.384).abs() < 0.0005);

        let fade = wgsl_const(src, "COAST2WATER_FADEDEPTH") + 0.5;
        assert!((0.47 / fade - 0.43925).abs() < 1e-5);
        assert!((0.60 / fade - 0.56075).abs() < 1e-5);
        for a in [0.0, 0.25, 0.44, 1.0] {
            let t = a * a * (3.0 - 2.0 * a);
            let [r, g, b] = std::array::from_fn(|i| shallow[i] * 0.3 * (1.0 - t) + deep[i] * t);
            assert!(g > 0.0 && b >= g && r / g <= 0.4167);
        }
    }

    /// Тон тени — ОДИН на всю сцену, но не константа шейдера: его выбирает
    /// СЕЗОН карты (`if GetSeasonType=2 then SetCurrentColorTableIndex(6)`,
    /// `dogenerate.inc:2075-2077`). Поэтому у всех ЧЕТЫРЁХ объектных
    /// шейдеров — земля (`ground.wgsl`), юнит (`vat.wgsl`), здание
    /// (`team_tint.wgsl`), деревья/`Default` (`fog_veil.wgsl`) — он приходит
    /// ОДНИМ uniform'ом `shadow_tint` и применяется ОДНОЙ формулой:
    /// разъехаться они не имеют права, солдат в тени дерева и земля под ним
    /// темнеют одним множителем.
    #[test]
    fn ground_and_units_share_the_shadow_tint() {
        for (name, src) in [
            ("ground.wgsl", include_str!("ground.wgsl")),
            ("vat.wgsl", include_str!("vat.wgsl")),
            ("team_tint.wgsl", include_str!("team_tint.wgsl")),
            ("fog_veil.wgsl", include_str!("fog_veil.wgsl")),
        ] {
            assert!(
                src.contains("var<uniform> shadow_tint: vec4<f32>;"),
                "{name}: тон тени не объявлен uniform'ом"
            );
            assert!(
                src.contains("sh + shadow_tint.rgb * (1.0 - sh)"),
                "{name}: тон тени применяется не той формулой"
            );
            assert!(
                !src.contains("const SHADOW_TINT"),
                "{name}: тон тени снова зашит константой — зима его не сдвинет"
            );
        }
        // Единственный источник числа — таблица палитры по сезону.
        let summer = client::logic::season::shadow_tint(false);
        let winter = client::logic::season::shadow_tint(true);
        assert!(
            (f64::from(summer[0]) - 140.0 / 255.0).abs() < 5e-4,
            "{summer:?}"
        );
        assert!(
            (f64::from(winter[2]) - 200.0 / 255.0).abs() < 5e-4,
            "{winter:?}"
        );
    }

    /// Тон тени обоих сезонов — БАЙТЫ палитры игры, а не подобранные числа:
    /// таблица 0 `140,140,140` (`colors.lib:33`) и таблица 6 `winter`
    /// `180,180,200` (`colors.lib:95-96`).
    #[test]
    fn shadow_tint_of_both_seasons_comes_from_the_palette() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let summer = client::logic::season::shadow_tint(false);
        let want = palette_channel(&dir, "ShadowBlendingDiffuse");
        assert!(
            (f64::from(summer[0]) - want).abs() < 5e-4,
            "лето {summer:?} != {want} из таблицы 0 colors.lib"
        );
        let winter = client::logic::season::shadow_tint(true);
        let bytes = named_table_channels(&dir, "winter", "ShadowBlendingDiffuse");
        for (i, want) in bytes.iter().enumerate().take(3) {
            assert!(
                (f64::from(winter[i]) - want).abs() < 5e-4,
                "зима, канал {i}: {} != {want} из таблицы `winter` colors.lib",
                winter[i]
            );
        }
        assert!(winter[2] > winter[0], "зимняя тень синее: {winter:?}");
    }

    /// Каналы поля ИМЕНОВАННОЙ статической таблицы палитры (`Name = winter`),
    /// 0…1. Обычный [`palette_channel`] берёт первое вхождение, то есть
    /// таблицу 0.
    fn named_table_channels(dir: &std::path::Path, table: &str, key: &str) -> Vec<f64> {
        let text = std::fs::read_to_string(
            dir.join("data")
                .join("env")
                .join("colors")
                .join("colors.lib"),
        )
        .expect("colors.lib читается");
        let tail = text
            .split_once(&format!("Name = {table}"))
            .unwrap_or_else(|| panic!("в colors.lib нет таблицы {table}"))
            .1;
        let line = tail
            .lines()
            .find(|l| l.trim_start().starts_with(&format!("{key} ")))
            .unwrap_or_else(|| panic!("в таблице {table} нет {key}"));
        line.split_once('=')
            .expect("знак равенства")
            .1
            .split(',')
            .map(|c| c.trim().parse::<f64>().expect("число канала") / 255.0)
            .collect()
    }

    /// Значение поля палитры `env/colors/colors.lib` из СТАТИЧЕСКОЙ ТАБЛИЦЫ 0
    /// (`Name = default`): первое вхождение ключа после `statictables` — оно и
    /// принадлежит таблице 0, потому что таблицы 1..11 идут ниже и заданы
    /// ссылкой `refkey=.statictables[0]` (`colors.lib:45`).
    ///
    /// Возвращается первый компонент строки `140,140,140,255` в долях: все
    /// значения света в таблице 0 серые.
    fn palette_channel(dir: &std::path::Path, key: &str) -> f64 {
        let text = std::fs::read_to_string(
            dir.join("data")
                .join("env")
                .join("colors")
                .join("colors.lib"),
        )
        .expect("colors.lib читается");
        let tables = text
            .split_once("statictables")
            .expect("статические таблицы")
            .1;
        let line = tables
            .lines()
            .find(|l| l.trim_start().starts_with(&format!("{key} ")))
            .unwrap_or_else(|| panic!("в colors.lib нет {key}"));
        let value = line.split_once('=').expect("знак равенства").1;
        let first = value.split(',').next().expect("первый канал").trim();
        first.parse::<f64>().expect("число канала") / 255.0
    }

    /// Свет ЮНИТА — тоже произведение данных игры, и берётся оно из живых
    /// файлов парсером кирпича N-C17a-1.
    ///
    /// Фрагментник оригинала (`unit.smx9.id8.frag:29-31`) складывает
    /// `gl_FrontLightModelProduct.sceneColor + gl_FrontLightProduct[0].*`, то
    /// есть покомпонентные произведения материала на источник. Материал —
    /// `ref/refunit.mat` (на него `refurl`-ом смотрят все секции
    /// `units/units.mat`), источник — статическая таблица 0 палитры. Тест
    /// разбирает оба файла и сверяет с входами шейдера: подобрать «что
    /// покрасивее» мимо данных не выйдет.
    #[test]
    fn unit_light_is_the_product_of_the_original_data() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let path = dir
            .join("data")
            .join("materials")
            .join("ref")
            .join("refunit.mat");
        let sections = importer::text::parse_mat_file(&dir, &path);
        let front = &sections.first().expect("секция refunit.mat").1.front;
        let fallback = VatSurface::new(None, false);
        let [a, d, s] = light_products(front);
        assert_eq!(
            (fallback.ambient, fallback.diffuse, fallback.specular),
            (a, d, s)
        );
        let close = |a: f64, b: f64| (a - b).abs() < 5e-7;
        for (got, key) in [
            (LS_AMBIENT, "LSAmbient"),
            (LS_DIFFUSE, "LSDiffuse"),
            (LS_SPECULAR, "LSSpecular"),
            (LIGHT_MODEL_AMBIENT, "Ambient"),
        ] {
            let want = palette_channel(&dir, key);
            assert!(
                close(f64::from(got), want),
                "{key} = {got} != {want} из colors.lib"
            );
        }
        // Свод (`shaders-plan.md` §4.3): 0.387 + 0.735·N·L, блик 0.251 при
        // shininess 32. Числа здесь не задают шейдер, а ловят опечатку в
        // разборе выше.
        let ambient = f64::from(front.ambient.r) * (1.0 + palette_channel(&dir, "LSAmbient"));
        let diffuse = f64::from(front.diffuse.r) * palette_channel(&dir, "LSDiffuse");
        assert!(
            (ambient - 0.387_254).abs() < 5e-6,
            "амбиент юнита {ambient}"
        );
        assert!((diffuse - 0.735_294).abs() < 5e-6, "диффуз юнита {diffuse}");
    }

    /// Достаём именно uniform установленного материала. Через этот же путь
    /// проходят дочерние меши и части с уже готовой геометрией VAT.
    fn installed_surface(model: &importer::UnitModel) -> VatSurface {
        installed_unit(model).0
    }

    fn installed_unit(model: &importer::UnitModel) -> (VatSurface, VatKey) {
        let mut materials = Assets::default();
        let batch = bake_part(model, &model.sid, VAT_TEXTURE_LIMIT)
            .unwrap()
            .into_batch(
                &mut Assets::default(),
                &mut Assets::default(),
                &mut Assets::default(),
                &mut materials,
            );
        let material = materials.get(&batch.material).unwrap();
        (material.surface, material.into())
    }

    #[test]
    fn unit_winding_preserves_a_right_handed_basis() {
        let [u, v, w] =
            [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| Vec3::from(vat::to_bevy(axis.to_array())));
        assert_eq!(u.cross(v), w);
    }

    #[test]
    fn unit_culling_uses_material_of_current_part() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        for (sid, back) in [
            ("pikeman", true),
            ("peaaus", true),
            ("battleship", false),
            ("ferry", false),
        ] {
            let parts = importer::load_unit_parts(&dir, sid).unwrap();
            assert!(!parts.is_empty());
            for part in parts {
                let mut model = part.model;
                let key = installed_unit(&model).1;
                assert_eq!(key.cull_back, back, "{}", model.sid);
                if sid == "pikeman" {
                    model.material = None;
                    assert!(!installed_unit(&model).1.cull_back);
                }
            }
        }
    }

    #[test]
    fn unit_rim_preserves_negative_normal_dot_eye() {
        let shader = include_str!("vat.wgsl");
        let (vertex, frag) = shader.split_once("@fragment").unwrap();
        assert!(vertex.contains("out.world_nrm = normalize("));
        assert!(frag.contains("n = in.world_nrm;"));
        assert!(!frag.contains("n = -n"));
        assert!(frag.contains("edge_bias(1.0 - max(dot(v, n), 0.0), EDGE_WIDTH)"));
        let power = wgsl_const(shader, "EDGE_WIDTH").log2() / 0.5f64.log2();
        for (dot, expected) in [(-1.0f64, 0.8), (0., 0.8), (1., 0.02)] {
            let bias = (1. - dot.max(0.)).powf(power);
            let scale = wgsl_const(shader, "EDGE_MIN_SCALE")
                .max(wgsl_const(shader, "EDGE_MUL_SCALE") * bias);
            assert!((scale * wgsl_const(shader, "EDGE_ADD_DIFF") - expected).abs() < 1e-9);
        }
    }

    #[test]
    fn unit_light_uses_each_live_part_and_survives_model_and_vat_caches() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        for (sid, specular) in [("pikeman", 64.0 / 255.0), ("battleship", 0.0)] {
            let fresh = importer::load_unit_uncached(&dir, sid).unwrap();
            let actual = installed_surface(&fresh);
            assert_eq!(actual.specular.truncate(), Vec3::splat(specular), "{sid}");
            assert_eq!(actual.ambient.w, 32.0);
            assert_eq!(actual.diffuse.w, 1.0);
            assert_eq!(
                actual.ambient.truncate(),
                Vec3::splat(0.25 * (1.0 + 140.0 / 255.0))
            );
            assert_eq!(
                actual.diffuse.truncate(),
                Vec3::splat(0.78125 * (240.0 / 255.0))
            );
            let _ = importer::load_unit(&dir, sid).unwrap();
            let cached = importer::load_unit(&dir, sid).unwrap();
            assert_eq!(cached.material, fresh.material);
            assert!(vat::load_or_bake(&importer::cache_dir(), &cached, cached.scale.xyz).1);
            assert_eq!(installed_surface(&cached), actual);
        }
        let parts = importer::load_unit_parts(&dir, "peaaus").unwrap();
        assert!(parts.len() > 1);
        for (i, part) in parts.iter().enumerate() {
            assert_eq!(
                installed_surface(&part.model).params.y,
                f32::from(i == 0),
                "{}",
                part.model.sid
            );
        }
    }

    #[test]
    fn unit_light_preserves_rgb_emission_and_diffuse_alpha() {
        let mut info = importer::text::MaterialInfo::default();
        info.front.ambient = importer::text::Rgba::splat(0.0);
        info.front.emission.r = 0.4;
        info.front.emission.b = 0.75;
        info.front.specular.g = 0.2;
        info.front.diffuse.b = 0.1;
        info.front.diffuse.a = 0.3;
        info.front.shininess = 14;
        let actual = VatSurface::new(Some(&importer::MaterialProperties::from(&info)), true);
        assert_eq!(actual.ambient, Vec4::new(0.4, 0.0, 0.75, 14.0));
        assert_eq!(actual.diffuse.z, 0.1 * LS_DIFFUSE);
        assert_eq!(actual.diffuse.w, 0.3);
        assert_eq!(actual.specular.truncate(), Vec3::Y * (0.2 * LS_SPECULAR));
    }

    /// Шесть констант контурного света — дословно из фрагментника оригинала.
    ///
    /// Числа стоят в `unit.smx9.id8.frag:10-15` объявлениями `const float`;
    /// тест их оттуда и читает. Два следствия, ради которых он написан:
    /// `edgeMulLight = 0` (вклад ambient+diffuse в контур выключен) и
    /// `edgeMinLength = 0` (порог не отсекает ничего никогда) — стоит кому-то
    /// «оживить» их по здравому смыслу, и силуэт разойдётся с оригиналом.
    #[test]
    fn unit_rim_constants_match_the_original() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let frag = std::fs::read_to_string(
            dir.join("data")
                .join("shaders")
                .join("obj")
                .join("unit.smx9.id8.frag"),
        )
        .expect("фрагментник юнита читается");
        // `const float edgeWidth = 0.1;` / `const vec4 edgeAddDiff = vec4(0.2, …);`
        let glsl_const = |name: &str| -> f64 {
            let tail = frag
                .split_once(&format!("{name} "))
                .unwrap_or_else(|| panic!("в шейдере игры нет {name}"))
                .1;
            let body = tail
                .split_once('=')
                .expect("знак равенства")
                .1
                .split_once(';')
                .expect("точка с запятой")
                .0
                .trim()
                .trim_start_matches("vec4(")
                .trim_end_matches(')');
            body.split(',')
                .next()
                .expect("первый компонент")
                .trim()
                .parse::<f64>()
                .expect("число константы")
        };
        let src = include_str!("vat.wgsl");
        for (ours, theirs) in [
            ("EDGE_WIDTH", "edgeWidth"),
            ("EDGE_MIN_SCALE", "edgeMinScale"),
            ("EDGE_MUL_SCALE", "edgeMulScale"),
            ("EDGE_ADD_DIFF", "edgeAddDiff"),
            ("EDGE_MUL_LIGHT", "edgeMulLight"),
            ("EDGE_MIN_LENGTH", "edgeMinLength"),
        ] {
            let want = glsl_const(theirs);
            let got = wgsl_const(src, ours);
            assert!(
                (got - want).abs() < 1e-9,
                "{ours} = {got}, а в {theirs} оригинала {want}"
            );
        }
    }

    /// Юнит считает свет там же, где масть, — в ГАММЕ, и заканчивает
    /// фрагмент возвратом в линейное пространство. Диффузка оригинала лежит в
    /// `tfRGBA` (= `GL_RGBA`): `texture2D` отдаёт сырой байт, и всё умножение
    /// на свет идёт по нему. Считать свет в линейном — это другая кривая, и
    /// именно её сюда и тянет каждый раз, когда шейдер правят «на глаз».
    #[test]
    fn unit_light_is_applied_in_gamma_space() {
        let src = include_str!("vat.wgsl");
        let frag = src.split_once("@fragment").expect("фрагментник").1;
        assert!(
            frag.contains("tint_encode(apply_tint("),
            "свет считается по линейному цвету — где возврат в гамму?"
        );
        assert!(
            frag.contains("tint_decode(lit)"),
            "в кадр уходит гамма вместо линейного цвета"
        );
        // Блик и контур обязаны доехать до применения, а не остаться
        // константами в шапке.
        for part in [
            "surface.specular.rgb",
            "edgelight",
            "surface.ambient.rgb",
            "surface.diffuse.rgb",
            "surface.ambient.w",
            "surface.diffuse.a",
            "surface.params.y",
        ] {
            assert!(frag.contains(part), "{part} посчитан, но не применён");
        }
        // Тумана дальности у оригинала на игровых палитрах нет (FogMode = 0,
        // `colors.lib:36`): мёртвую ветку `fogMode > 0` в порт не берём, и
        // никаких `FogStart`/`FogEnd` в шейдере быть не должно.
        for dead in ["FOG_START", "FOG_END", "FOG_DENSITY"] {
            assert!(
                !frag.contains(dead),
                "{dead}: туман дальности в порт не берём"
            );
        }
    }

    /// СВЕТ ОКРУЖЕНИЯ: источник — та же статическая таблица 0 палитры, что у
    /// юнита и здания, а материал у каждого объекта свой, поэтому продукт
    /// считает [`FogVeil::lit`], а не константа шейдера.
    ///
    /// Тест держит от подгонки «на глаз» числа источника (`colors.lib`), тон
    /// тени и сам продукт на живом материале `env.mat`.
    #[test]
    fn env_light_is_the_product_of_the_original_data() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let close = |a: f64, b: f64| (a - b).abs() < 5e-7;
        // Источник — из палитры, а не из головы.
        for (name, got, key) in [
            ("LS_AMBIENT", f64::from(LS_AMBIENT), "LSAmbient"),
            ("LS_DIFFUSE", f64::from(LS_DIFFUSE), "LSDiffuse"),
            ("LS_SPECULAR", f64::from(LS_SPECULAR), "LSSpecular"),
            (
                "LIGHT_MODEL_AMBIENT",
                f64::from(LIGHT_MODEL_AMBIENT),
                "Ambient",
            ),
        ] {
            let want = palette_channel(&dir, key);
            assert!(close(got, want), "{name} {got} != {want} из colors.lib");
        }
        // Тон тени окружения — тот же uniform, что у земли, юнитов и зданий
        // (тест `ground_and_units_share_the_shadow_tint`), а его летнее
        // значение — байт палитры.
        let tint = f64::from(client::logic::season::SHADOW_TINT_SUMMER[0]);
        assert!(
            (tint - palette_channel(&dir, "ShadowBlendingDiffuse")).abs() < 5e-4,
            "тон тени окружения {tint} должен быть 140/255"
        );

        // Продукт на ЖИВОМ материале: у россыпи камней `env.mat:31-33`
        // переопределён амбиент 0.4, остальное приходит по `refurl` из
        // `refbase.mat:81-106` (D 0.78125, S 0, shininess 16).
        let stones = importer::text::find_material(&dir, "stones").expect("материал stones");
        let lit = FogVeil::default().lit(&stones.front);
        let want_ambient = f64::from(stones.front.ambient.r)
            * (f64::from(LIGHT_MODEL_AMBIENT) + palette_channel(&dir, "LSAmbient"))
            + f64::from(stones.front.emission.r);
        let want_diffuse = f64::from(stones.front.diffuse.r) * palette_channel(&dir, "LSDiffuse");
        assert!(
            close(f64::from(lit.light_ambient.x), want_ambient),
            "амбиент камней {} != {want_ambient}",
            lit.light_ambient.x
        );
        assert!(
            close(f64::from(lit.light_diffuse.x), want_diffuse),
            "диффуз камней {} != {want_diffuse}",
            lit.light_diffuse.x
        );
        assert_eq!(
            lit.light_ambient.w,
            f32::from(stones.front.shininess),
            "shininess едет в w амбиента"
        );
        assert_eq!(
            lit.light_diffuse.w, stones.front.diffuse.a,
            "альфа материала"
        );
        assert_eq!(lit.light_specular.w, 1.0, "свет оригинала включён");
        // Числовое следствие для камней: 0.6196 + 0.7353·N·L, блик нулевой.
        assert!((want_ambient - 0.619_607).abs() < 5e-6, "{want_ambient}");
        assert!((want_diffuse - 0.735_294).abs() < 5e-6, "{want_diffuse}");
        assert_eq!(lit.light_specular.x, 0.0, "блика у камней нет");
    }

    /// Класс `None` — это класс `Default` без блока тени, но ТОЛЬКО в ветке
    /// SM20.
    ///
    /// Тест сверяет тексты игры: выкидываем из `def.pvl.smx3.frag` (класс
    /// `Default` ветки SM20, `shaders.lib:54-55`) строки про тень — и обязаны
    /// получить `pvl.frag` (класс `None`, `shaders.lib:80-81`) слово в слово.
    ///
    /// На SM30 — а это дефолт (`config.res:375`) и то, что считаем мы, —
    /// равенство НЕ выполняется: `Default` там `def.ppl.*`
    /// (`shaders.lib:953-954`) со светом во фрагменте, а `None` остаётся той
    /// же парой `pvl.*` (`shaders.lib:979-980`) со светом в вершине. Вторая
    /// половина теста это и фиксирует. Отдельного кода класс `None` у нас всё
    /// равно не требует: блок тени под флагом «у солнца включены тени».
    #[test]
    fn env_class_none_is_the_sm20_default_without_shadow() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let obj = dir.join("data").join("shaders").join("obj");
        let read = |name: &str| {
            std::fs::read_to_string(obj.join(name))
                .unwrap_or_else(|e| panic!("{name} читается: {e}"))
                .replace("\r\n", "\n")
        };
        // Из текста убираются строки про тень: объявления уник, комментарий
        // раздела и весь блок `if(shadowed==1){…}` по балансу скобок.
        let strip_shadow = |src: &str| {
            let mut out: Vec<String> = Vec::new();
            let mut depth = 0i32;
            let mut skipping = false;
            for line in src.lines() {
                if skipping {
                    let open = i32::try_from(line.matches('{').count()).expect("скобки");
                    let close = i32::try_from(line.matches('}').count()).expect("скобки");
                    depth += open - close;
                    if depth <= 0 {
                        skipping = false;
                    }
                    continue;
                }
                if line.contains("if(shadowed==1)") {
                    skipping = true;
                    continue;
                }
                if line.to_ascii_lowercase().contains("shadow") {
                    continue;
                }
                let line = line.trim_end();
                // Пустые строки на стыке вырезанного блока значения не имеют.
                if !line.is_empty() {
                    out.push(line.to_string());
                }
            }
            out
        };
        assert_eq!(
            strip_shadow(&read("def.pvl.smx3.frag")),
            strip_shadow(&read("pvl.frag")),
            "в ветке SM20 класс None разошёлся с классом Default не только тенью"
        );
        // То же у вершинников: `None` не считает координату теневой карты
        // (`gl_TexCoord[3]` и уника `cameraMVM`), всё остальное общее.
        let vert = |name: &str| {
            strip_shadow(&read(name))
                .into_iter()
                .filter(|l| !l.contains("cameraMVM") && !l.contains("gl_TexCoord[3]"))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            vert("def.pvl.sm.vert"),
            vert("pvl.vert"),
            "вершинники классов Default и None ветки SM20 разошлись не только тенью"
        );
        // SM30: `None` считает свет в ВЕРШИНЕ (`pvl.vert:18-20` — ambient,
        // diffuse, specular; `:31-32` — сумма в интерполянты), а `Default`
        // во фрагменте (`def.ppl.smx9.frag:15-17`). «Минус тень» тут не
        // работает, и это записано в шапке `fog_veil.wgsl`.
        let none_vert = read("pvl.vert");
        let def_frag = read("def.ppl.smx9.frag");
        assert!(
            none_vert.contains("vec4 ambient=gl_FrontLightModelProduct.sceneColor"),
            "класс None ветки SM30 перестал считать свет в вершине"
        );
        assert!(
            !read("pvl.frag").contains("gl_FrontLightProduct"),
            "во фрагментнике класса None появился свет"
        );
        assert!(
            def_frag.contains("vec4 ambient=gl_FrontLightModelProduct.sceneColor"),
            "класс Default ветки SM30 перестал считать свет во фрагменте"
        );
    }

    /// Свет объекта окружения обязан пережить раздачу маски тумана: она ходит
    /// по ВСЕМ материалам ([`sync_fog_veil`]) и до кирпича N-C17a-4 заменяла
    /// расширение целиком — вместе с продуктами материала.
    #[test]
    fn fog_veil_update_keeps_the_env_light() {
        let front = importer::text::FaceProperties::default();
        let mut m = FoggedMaterial {
            base: StandardMaterial::default(),
            extension: FogVeil::default().lit(&front),
        };
        let res = FogVeilRes {
            mask: None,
            extent: Vec2::splat(64.0),
            enabled: true,
            winter: false,
        };
        m.set_veil(&res.veil());
        assert_eq!(m.extension.params.x, 64.0, "размер карты доехал");
        assert_eq!(
            m.extension.light_specular.w, 1.0,
            "раздача тумана погасила свет оригинала"
        );
        assert!(m.extension.light_diffuse.x > 0.0, "диффуз материала стёрт");
    }

    /// Свет ЗДАНИЯ — то же произведение данных игры, что у юнита, но с
    /// материалом `ref/refbuilding.mat` (`shaders-plan.md` §4.3).
    ///
    /// Фрагментник оригинала `build.ppl.smx9.id7.frag:15-17` складывает
    /// `gl_FrontLightModelProduct.sceneColor + gl_FrontLightProduct[0].*` —
    /// покомпонентные произведения материала на источник. Тест разбирает
    /// живой `.mat` парсером кирпича N-C17a-1 и палитру `colors.lib` и
    /// сверяет с константами шейдера: подобрать «что покрасивее» мимо данных
    /// не выйдет.
    #[test]
    fn building_light_is_the_product_of_the_original_data() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let path = dir
            .join("data")
            .join("materials")
            .join("ref")
            .join("refbuilding.mat");
        let sections = importer::text::parse_mat_file(&dir, &path);
        let front = &sections.first().expect("секция refbuilding.mat").1.front;
        let src = include_str!("team_tint.wgsl");
        let close = |a: f64, b: f64| (a - b).abs() < 5e-7;

        for (name, want) in [
            ("MAT_AMBIENT", front.ambient.r),
            ("MAT_DIFFUSE", front.diffuse.r),
            ("MAT_SPECULAR", front.specular.r),
            ("MAT_EMISSION", front.emission.r),
            ("MAT_SHININESS", f32::from(front.shininess)),
        ] {
            let got = wgsl_const(src, name);
            assert!(
                close(got, f64::from(want)),
                "{name} шейдера {got} != {want} из refbuilding.mat"
            );
        }
        for (name, key) in [
            ("LS_AMBIENT", "LSAmbient"),
            ("LS_DIFFUSE", "LSDiffuse"),
            ("LS_SPECULAR", "LSSpecular"),
            ("LIGHT_MODEL_AMBIENT", "Ambient"),
        ] {
            let want = palette_channel(&dir, key);
            let got = wgsl_const(src, name);
            assert!(
                close(got, want),
                "{name} шейдера {got} != {want} из colors.lib"
            );
        }
        // Свод `shaders-plan.md` §4.3: 0.243 + 0.605·N·L, блик нулевой.
        let ambient = f64::from(front.ambient.r) * (1.0 + palette_channel(&dir, "LSAmbient"));
        let diffuse = f64::from(front.diffuse.r) * palette_channel(&dir, "LSDiffuse");
        assert!(
            (ambient - 0.242_980).abs() < 5e-6,
            "амбиент здания {ambient}"
        );
        assert!(
            (diffuse - 0.605_308).abs() < 5e-6,
            "диффуз здания {diffuse}"
        );
        assert!(
            f64::from(front.specular.r) == 0.0,
            "у здания нет блика — Specular = 0"
        );
        // Выходная альфа фрагмента — `gl_FrontMaterial.diffuse.a`
        // (`build.frag:24`), у здания это 1 (`refbuilding.mat:91`); у нас её
        // держит uniform `ghost.x` с дефолтом [`SOLID`].
        assert!(
            close(f64::from(front.diffuse.a), f64::from(SOLID.x)),
            "альфа материала здания {} != дефолта ghost.x {}",
            front.diffuse.a,
            SOLID.x
        );
        // `LIGHT_MODEL_AMBIENT` — не якорь данных, а ДОПУЩЕНИЕ «`Ambient`
        // палитры = `GL_LIGHT_MODEL_AMBIENT`» (`shaders-plan.md` §6 п.6). Ссылка
        // на него обязана стоять рядом с константой: без неё комментарий
        // `colors.lib:24` читается как доказанный факт, каким не является.
        let head = src
            .split("const LIGHT_MODEL_AMBIENT")
            .next()
            .expect("объявление LIGHT_MODEL_AMBIENT");
        let from = head.char_indices().rev().nth(700).map_or(0, |(i, _)| i);
        assert!(
            head[from..].contains("§6 п.6"),
            "рядом с LIGHT_MODEL_AMBIENT нет ссылки на допущение shaders-plan.md §6 п.6"
        );
        // Тон тени — общий у земли, юнитов и зданий: один uniform и одна
        // формула (тест `ground_and_units_share_the_shadow_tint`).
        assert!(
            src.contains("sh + shadow_tint.rgb * (1.0 - sh)"),
            "тон тени зданий разъехался с юнитами"
        );
    }

    /// «В оригинале есть» ≠ «этим пользуются»: числа `refbuilding.mat` живы
    /// ровно потому, что на шаблон ссылается почти вся библиотека зданий.
    ///
    /// Тест разбирает `buildings/buildings.mat` целиком и проверяет обе
    /// стороны: подавляющее большинство материалов приезжает с ambient
    /// 0.15686 / diffuse 0.64314, а те, кто НЕ приезжает, названы поимённо —
    /// два моста (свои числа) и двое лесов конструктора (шаблон `refbase`).
    /// Стоит игре обновиться и разойтись с этим — тест покажет, что константа
    /// шейдера перестала быть общей.
    #[test]
    fn buildings_really_use_the_reference_material() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let path = dir
            .join("data")
            .join("materials")
            .join("buildings")
            .join("buildings.mat");
        let sections = importer::text::parse_mat_file(&dir, &path);
        assert!(sections.len() > 400, "секций {}", sections.len());
        let src = include_str!("team_tint.wgsl");
        let amb = wgsl_const(src, "MAT_AMBIENT") as f32;
        let dif = wgsl_const(src, "MAT_DIFFUSE") as f32;
        let mut others: Vec<&str> = Vec::new();
        let mut same = 0usize;
        for (name, mat) in &sections {
            if (mat.front.ambient.r - amb).abs() < 5e-6 && (mat.front.diffuse.r - dif).abs() < 5e-6
            {
                same += 1;
            } else {
                others.push(name.as_str());
            }
        }
        others.sort_unstable();
        assert_eq!(
            others,
            ["detail", "detailw", "misbridge", "misbridgew"],
            "список материалов зданий со СВОИМ светом изменился"
        );
        assert!(
            same * 100 / sections.len() >= 99,
            "материалов с общим светом всего {same} из {}",
            sections.len()
        );
    }

    /// Чем шейдер здания id7 ОТЛИЧАЕТСЯ от шейдера юнита id8 — и чем нет.
    ///
    /// Отличие ровно одно и читается в самом файле оригинала: у id7 нет
    /// контурного света (ни одной из шести edge-констант `unit.smx9.id8.frag`)
    /// — слагаемых три. Общее: та же строка масти, тот же блик со степенью
    /// `gl_FrontMaterial.shininess`, та же константная альфа. Тест читает
    /// фрагментник игры, а не пересказ спеки.
    #[test]
    fn building_shader_id7_has_no_rim_light() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let frag = std::fs::read_to_string(
            dir.join("data")
                .join("shaders")
                .join("obj")
                .join("build.ppl.smx9.id7.frag"),
        )
        .expect("build.ppl.smx9.id7.frag читается");
        assert!(
            !frag.contains("edge"),
            "в id7 нашёлся контурный свет — тогда его нужно переносить"
        );
        for line in [
            "vec4 ambient=gl_FrontLightModelProduct.sceneColor+gl_FrontLightProduct[0].ambient;",
            "vec4 diffuse=max(dot(l, n), 0.0)*gl_FrontLightProduct[0].diffuse;",
            "vec4 color=tex0*(ambient+diffuse)+specular;",
            "color.a=gl_FrontMaterial.diffuse.a;",
        ] {
            assert!(frag.contains(line), "в id7 нет строки: {line}");
        }
        assert!(
            frag.contains("gl_FrontMaterial.shininess)*gl_FrontLightProduct[0].specular;"),
            "блик id7 возводится в степень shininess материала"
        );
        // У нас — те же три слагаемых и ни одного edge-имени.
        let ours = include_str!("team_tint.wgsl");
        for dead in ["EDGE_WIDTH", "EDGE_ADD_DIFF", "edgelight"] {
            assert!(!ours.contains(dead), "{dead}: контура у зданий нет");
        }
    }

    /// Свет здания применяется в ГАММЕ и штатным PBR Bevy больше не считается.
    ///
    /// `texture2D` оригинала отдаёт сырой байт (диффузка в GL_RGBA), поэтому
    /// весь свет id7 живёт в гамме; наша приезжает линейной, и порядок
    /// «в гамму → свет → обратно» обязан совпадать с юнитом и землёй.
    #[test]
    fn building_light_is_applied_in_gamma_space() {
        let src = include_str!("team_tint.wgsl");
        let frag = src.split_once("@fragment").expect("фрагментник").1;
        assert!(
            frag.contains("let tex0 = tint_encode(tex);"),
            "свет считается по линейному цвету — где возврат в гамму?"
        );
        assert!(
            frag.contains("tint_decode(lit)"),
            "в кадр уходит гамма вместо линейного цвета"
        );
        assert!(
            !src.contains("apply_pbr_lighting"),
            "здание больше не светится штатным PBR: свет берётся из данных игры"
        );
        for part in ["BUILDING_AMBIENT", "BUILDING_DIFFUSE", "BUILDING_SPECULAR"] {
            assert!(frag.contains(part), "{part} посчитан, но не применён");
        }
        // Тумана дальности у оригинала на игровых палитрах нет (FogMode = 0).
        for dead in ["FOG_START", "FOG_END", "FOG_DENSITY"] {
            assert!(
                !frag.contains(dead),
                "{dead}: туман дальности в порт не берём"
            );
        }
    }

    /// Свет земли — не подобранная пара чисел, а ПРОИЗВЕДЕНИЕ данных игры.
    ///
    /// `gl_FrontLightProduct = материал × источник`: у материала тайла
    /// `Ambient = .15686`, `Diffuse = .78125` (`reftile.mat:80-91`), у
    /// источника — нейтральная тройка таблицы 0 `LSAmbient = 140/255`,
    /// `LSDiffuse = 240/255` (`colors.lib:27-29`), глобальный амбиент модели
    /// освещения `255` (`colors.lib:24`). Тест держит связь констант шейдера
    /// с этими файлами: подкрутить тон, тронув их, не выйдет — тон живёт в
    /// экранном проходе (`render/tone.wgsl`), а невязка света подписана
    /// отдельной константой `GROUND_LIGHT_GAP`.
    #[test]
    fn ground_light_is_the_product_of_the_original_data() {
        let src = include_str!("ground.wgsl");
        let mat_ambient = 0.156_86_f64;
        let mat_diffuse = 0.781_25_f64;
        let ls_ambient = 140.0 / 255.0;
        let ls_diffuse = 240.0 / 255.0;
        let ambient = wgsl_const(src, "GROUND_AMBIENT");
        let diffuse = wgsl_const(src, "GROUND_DIFFUSE");
        assert!(
            (ambient - mat_ambient * (1.0 + ls_ambient)).abs() < 5e-6,
            "амбиент земли {ambient} != matAmbient·(1 + LSAmbient)"
        );
        assert!(
            (diffuse - mat_diffuse * ls_diffuse).abs() < 5e-6,
            "диффуз земли {diffuse} != matDiffuse·LSDiffuse"
        );
    }

    /// На земле сглаживаем край аппаратным PCF без дополнительных чтений.
    #[test]
    fn ground_shadow_keeps_the_nine_taps_of_the_original() {
        let src = include_str!("ground.wgsl");
        assert!(
            (wgsl_const(src, "SHADOW_STEP") - 1.0 / 512.0).abs() < 1e-12,
            "базовый шаг тапов земли обязан быть 1/512"
        );
        assert_eq!(
            src.matches("vec2<f32>(").count(),
            9,
            "тапов в решётке ровно девять"
        );
        assert!(
            src.contains("taps[i] * (0.5 * SHADOW_STEP)")
                && src.contains("sh = sh + hit;")
                && !src.contains("step(0.999, hit)"),
            "земля сохраняет дробное покрытие на половине исходного радиуса"
        );
        assert!(src.contains("let visibility = sh / 9.0;"));
        assert!(src.contains("return visibility * visibility;"));
        assert!(
            !src.contains("fetch_directional_shadow("),
            "земля не ходит штатным путём с блендом каскадов"
        );
    }

    /// Девять смещений тапа из НАШЕГО шейдера: массив `taps` внутри функции
    /// выборки. Возвращается множеством пар в текселях (−1, 0, 1).
    fn wgsl_taps(src: &str) -> std::collections::BTreeSet<(i32, i32)> {
        let body = src
            .split_once("array<vec2<f32>, 9>(")
            .expect("в шейдере нет решётки тапов")
            .1;
        let mut set = std::collections::BTreeSet::new();
        for item in body.split("vec2<f32>(").skip(1).take(9) {
            let args = item.split_once(')').expect("скобка тапа").0;
            let (x, y) = args.split_once(',').expect("две координаты");
            set.insert((
                x.trim().parse::<f64>().expect("x тапа") as i32,
                y.trim().parse::<f64>().expect("y тапа") as i32,
            ));
        }
        assert_eq!(set.len(), 9, "тапы обязаны быть девятью РАЗНЫМИ");
        set
    }

    /// Девять смещений тапа из ЖИВОГО фрагментника оригинала: аргумент
    /// `shadow2DProj` — либо голый `gl_TexCoord[3]` (тап 0,0), либо
    /// `gl_TexCoord[3] ± vec4( of, of, 0.0, 0.0)`; знак минуса стоит ПЕРЕД
    /// `vec4` (`unit.smx9.id8.frag:56`).
    fn original_taps(src: &str) -> std::collections::BTreeSet<(i32, i32)> {
        let mut set = std::collections::BTreeSet::new();
        for line in src.lines().filter(|l| l.contains("shadow2DProj")) {
            let Some(at) = line.find("vec4(") else {
                set.insert((0, 0));
                continue;
            };
            let sign = if line[..at].trim_end().ends_with('-') {
                -1
            } else {
                1
            };
            let args = line[at + "vec4(".len()..]
                .split_once(')')
                .expect("скобка тапа")
                .0;
            let mut it = args.split(',');
            let of = |s: Option<&str>| match s.expect("координата тапа").trim() {
                "of" => 1,
                "-of" => -1,
                "0.0" => 0,
                other => panic!("неизвестная координата тапа {other}"),
            };
            let x = of(it.next());
            let y = of(it.next());
            set.insert((sign * x, sign * y));
        }
        set
    }

    /// Текст фрагментника игры по имени файла (`data/shaders/obj/…`).
    fn game_frag(dir: &std::path::Path, name: &str) -> String {
        std::fs::read_to_string(dir.join("data").join("shaders").join("obj").join(name))
            .unwrap_or_else(|e| panic!("{name} читается: {e}"))
    }

    /// §12.1 спеки `shadow-9tap.md`: у ОРИГИНАЛА выборка тени объекта — ровно
    /// девять `shadow2DProj`, шаг `1.0/shadowSize`, делитель `9.0`, порог
    /// `<0.999`. У земли тапов столько же, но шаг ДРУГОЙ — жёсткий
    /// `1.0/512.0`, и это не описка: юниформ `shadowSize` земляному классу не
    /// привязан вовсе (`shaders.lib:930`), см. §4.
    ///
    /// Ветка юнита лежит внутри `#vendor_else` — живого препроцессора движка;
    /// в ветке `#vendor_ifdef ATI` кода нет ни строки, только комментарий.
    #[test]
    fn original_object_shaders_take_nine_taps_of_one_map_texel() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        for name in [
            "unit.smx9.id8.frag",
            "build.ppl.smx9.id7.frag",
            // дерево (класс id6) и класс `Default` — та же выборка дословно
            "tree.ppl.id6.frag",
            "def.ppl.smx9.frag",
        ] {
            let src = game_frag(&dir, name);
            assert_eq!(
                src.matches("shadow2DProj").count(),
                9,
                "{name}: тапов ровно девять"
            );
            assert!(
                src.contains("float of=1.0/shadowSize;"),
                "{name}: шаг тапа — тексель карты теней"
            );
            assert!(src.contains("sh=sh/9.0;"), "{name}: делитель девять");
            assert_eq!(
                src.matches("<0.999?0.0:1.0").count(),
                9,
                "{name}: каждый тап бинарен по порогу 0.999"
            );
        }
        let ground = game_frag(&dir, "hf.pvl.smx9.frag");
        assert_eq!(
            ground.matches("shadow2DProj").count(),
            9,
            "у земли тапов тоже девять"
        );
        assert!(
            ground.contains("const float of=1.0/512.0;"),
            "шаг земли — константа 1/512, а не размер карты"
        );
        assert!(
            !ground.contains("float of=1.0/shadowSize;"),
            "живая строка земли не должна зависеть от размера карты"
        );
    }

    /// Решётка общая, порог оригинала сохраняется только на объектах.
    #[test]
    fn nine_taps_are_the_same_grid_everywhere() {
        let ours = [
            ("ground.wgsl", include_str!("ground.wgsl")),
            ("vat.wgsl", include_str!("vat.wgsl")),
            ("team_tint.wgsl", include_str!("team_tint.wgsl")),
            ("fog_veil.wgsl", include_str!("fog_veil.wgsl")),
        ];
        let mut grid = None;
        for (name, src) in ours {
            let taps = wgsl_taps(src);
            if name != "ground.wgsl" {
                assert!(
                    src.contains("step(0.999, hit)"),
                    "{name}: порог бинаризации 0.999"
                );
            }
            assert!(
                src.contains("sh / 9.0"),
                "{name}: покрытие делится на девять"
            );
            assert!(
                !src.contains("fetch_directional_shadow("),
                "{name}: каскадный бленд Bevy вместо девяти тапов"
            );
            match &grid {
                None => grid = Some(taps),
                Some(first) => assert_eq!(&taps, first, "{name}: решётка тапов разъехалась"),
            }
        }
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let want = original_taps(&game_frag(&dir, "unit.smx9.id8.frag"));
        assert_eq!(want.len(), 9, "у оригинала девять РАЗНЫХ тапов");
        assert_eq!(
            grid.expect("решётка"),
            want,
            "решётка тапов не совпала с оригинальной"
        );
        for name in [
            "build.ppl.smx9.id7.frag",
            "tree.ppl.id6.frag",
            "def.ppl.smx9.frag",
        ] {
            assert_eq!(
                original_taps(&game_frag(&dir, name)),
                want,
                "{name}: решётка оригинала не та же, что у юнита"
            );
        }
    }

    /// §12.2 и §12.3: шаг тапа у ОБЪЕКТОВ равен `1/сторона карты теней` и
    /// едет за `CR_SHADOW_MAP`, а шаг ЗЕМЛИ — нет. Это два разных механизма
    /// оригинала (§4), и «унификация» их сломала бы.
    ///
    /// Цепь из трёх звеньев проверяется целиком: (1) `.wgsl` объектов берут
    /// шаг из дефа, а не из числа; (2) деф считается по стороне карты;
    /// (3) сторона карты приходит из `CR_SHADOW_MAP`.
    #[test]
    fn object_shadow_step_follows_the_shadow_map_size() {
        for (name, src) in [
            ("vat.wgsl", include_str!("vat.wgsl")),
            ("team_tint.wgsl", include_str!("team_tint.wgsl")),
            ("fog_veil.wgsl", include_str!("fog_veil.wgsl")),
        ] {
            assert!(
                src.contains(&format!(
                    "const SHADOW_STEP: f32 = 1.0 / f32(#{{{SHADOW_MAP_SIZE_DEF}}}u);"
                )),
                "{name}: шаг тапа обязан быть 1/сторона карты, а не константа"
            );
        }
        let ground = include_str!("ground.wgsl");
        assert!(
            !ground.contains(SHADOW_MAP_SIZE_DEF),
            "шаг земли не имеет права зависеть от размера карты (`shaders.lib:930`)"
        );
        assert!(
            (wgsl_const(ground, "SHADOW_STEP") - 1.0 / 512.0).abs() < 1e-12,
            "базовый шаг земли — 1/512 (`hf.pvl.smx9.frag:22`)"
        );

        for size in [1024u32, 2048, 4096] {
            assert_eq!(
                shadow_map_size_def(size),
                ShaderDefVal::UInt(SHADOW_MAP_SIZE_DEF.into(), size),
                "деф обязан нести саму сторону карты"
            );
        }
        // `CR_SHADOW_MAP=0` — тени выключены; ноль в знаменателе константного
        // выражения WGSL не собирается, поэтому поднимаем до 1.
        assert_eq!(
            shadow_map_size_def(0),
            ShaderDefVal::UInt(SHADOW_MAP_SIZE_DEF.into(), 1)
        );

        // Третье звено: число в дефе — то самое, что попадёт в карту теней.
        let mut descriptor = RenderPipelineDescriptor::default();
        push_shadow_map_size(&mut descriptor, 4096);
        assert_eq!(
            descriptor.vertex.shader_defs,
            vec![ShaderDefVal::UInt(SHADOW_MAP_SIZE_DEF.into(), 4096)],
            "шейдер должен получить эффективную сторону карты"
        );
    }

    /// Сдвиг кастера — `glPolygonOffset(10.0, 2.0)` оригинала, и он ставится
    /// ТОЛЬКО пайплайну карты теней солнца.
    ///
    /// Числа взяты из бинаря (конструктор карты `0x0081bf4c`: `+0xcc` = 10.0,
    /// `+0xd0` = 2.0; порядок аргументов — по пушам в `0x0088fc7b-0x0088fc81`),
    /// см. [`SHADOW_POLYGON_OFFSET`]. Знак обратный: глубина Bevy реверсивная.
    /// В основном проходе сдвига быть не должно вовсе — он двигал бы саму
    /// геометрию.
    #[test]
    fn shadow_caster_bias_is_the_polygon_offset_of_the_original() {
        use bevy::render::render_resource::{
            CompareFunction, DepthStencilState, StencilState, TextureFormat,
        };
        let depth = || DepthStencilState {
            format: TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(CompareFunction::GreaterEqual),
            stencil: StencilState::default(),
            bias: DepthBiasState::default(),
        };
        assert_eq!(SHADOW_POLYGON_OFFSET.slope_scale, -10.0, "factor оригинала");
        assert_eq!(SHADOW_POLYGON_OFFSET.constant, -2, "units оригинала");

        // теневой вид направленного света
        let mut shadow = RenderPipelineDescriptor {
            depth_stencil: Some(depth()),
            ..default()
        };
        push_shadow_caster_bias(
            &mut shadow,
            MeshPipelineKey::DEPTH_PREPASS
                | MeshPipelineKey::VIEW_PROJECTION_ORTHOGRAPHIC
                | MeshPipelineKey::UNCLIPPED_DEPTH_ORTHO,
        );
        assert_eq!(
            shadow.depth_stencil.expect("глубина").bias,
            SHADOW_POLYGON_OFFSET
        );

        // основной проход: сдвига нет
        let mut main = RenderPipelineDescriptor {
            depth_stencil: Some(depth()),
            ..default()
        };
        push_shadow_caster_bias(&mut main, MeshPipelineKey::NONE);
        assert_eq!(
            main.depth_stencil.expect("глубина").bias,
            DepthBiasState::default(),
            "в основном проходе глубина не сдвигается"
        );
    }

    /// Сдвигов выборки в шейдерах объектов быть не должно: у оригинала их нет
    /// (`unit.smx9.id8.frag:48-63` — голый `gl_TexCoord[3]`), весь сдвиг
    /// лежит на кастере при ЗАПИСИ глубины. Страж от возврата
    /// `shadow_normal_bias`/`shadow_depth_bias` Bevy в момент выборки:
    /// сдвиг по нормали съедает тонкие детали силуэта (`shadows.md` §5, §6.2).
    #[test]
    fn object_shadow_does_not_bias_the_sample() {
        for (name, src) in [
            ("vat.wgsl", include_str!("vat.wgsl")),
            ("team_tint.wgsl", include_str!("team_tint.wgsl")),
            ("fog_veil.wgsl", include_str!("fog_veil.wgsl")),
            ("ground.wgsl", include_str!("ground.wgsl")),
        ] {
            let body = src
                .split_once("_shadow(")
                .expect("функция выборки тени")
                .1
                .split_once("\n}")
                .expect("конец функции")
                .0;
            assert!(
                !body.contains("shadow_normal_bias") && !body.contains("shadow_depth_bias"),
                "{name}: сдвиг выборки вернулся в тело выборки тени"
            );
        }
    }

    /// Земля НЕ гасит себя пеленой тумана — в отличие от трёх материалов
    /// [`FogVeiled`]. У оригинала туман это поверхность поверх сцены
    /// (`fog-of-war.md` §6.2), у нас — полотно `fow::update` над рельефом;
    /// земля, гасящая себя ещё и сама, чернела бы вдвое против юнита,
    /// стоящего на ней.
    #[test]
    fn ground_leaves_the_fog_to_the_canvas() {
        let src = include_str!("ground.wgsl");
        assert!(
            !src.contains("fog_darkness"),
            "у земли не должно быть собственной пелены"
        );
    }

    /// Три числа `const SUN_POS` — это ПОЛОЖЕНИЕ источника из живого файла
    /// игры, а не подобранный вектор: вершинник террейна считает
    /// `l = normalize(gl_LightSource[0].position.xyz - realpos.xyz)`
    /// (`hf.pvl.sm.vert:13`), то есть источник точечный, и позиция берётся
    /// из паттерна `light0` (`env/lights/light.ref`, `lights[0].Position`).
    /// Тот же вектор, нормированный, лежит в [`crate::scene::SUN_DIR`] —
    /// разъехаться им нельзя: тени сцены строит второй, свет земли первый.
    #[test]
    fn ground_sun_is_the_light_position_of_the_original() {
        let got = wgsl_vec3(include_str!("ground.wgsl"), "SUN_POS");
        // Нормировка обязана дать солнце сцены.
        let len = (got[0] * got[0] + got[1] * got[1] + got[2] * got[2]).sqrt();
        assert!((len - 20000.0).abs() < 1e-3, "длина позиции солнца {len}");
        for (i, want) in [
            f64::from(crate::scene::SUN_DIR.x),
            f64::from(crate::scene::SUN_DIR.y),
            f64::from(crate::scene::SUN_DIR.z),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(
                (got[i] / len - want).abs() < 1e-6,
                "SUN_POS/|SUN_POS| компонента {i} = {} != SUN_DIR {want}",
                got[i] / len
            );
        }
        // И оно обязано совпасть с файлом игры, если копия игры есть.
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let text = std::fs::read_to_string(
            dir.join("data")
                .join("env")
                .join("lights")
                .join("light.ref"),
        )
        .expect("light.ref");
        let want = light_ref_position(&text);
        assert_eq!(got, want, "SUN_POS != lights[0].Position из light.ref");
    }

    /// N-C125: свет здания и камера теней используют одну ось light0.
    /// Сверяем после округления до f32, как в WGSL. Саму позицию light0
    /// проверяет ground_sun_is_the_light_position_of_the_original.
    #[test]
    fn building_and_shadow_map_share_the_light0_direction() {
        let pos = wgsl_vec3(include_str!("ground.wgsl"), "SUN_POS");
        let length = pos.iter().map(|v| v * v).sum::<f64>().sqrt();
        let direction = pos.map(|v| (v / length) as f32);
        let building = include_str!("team_tint.wgsl");
        assert_eq!(wgsl_vec3(building, "SUN").map(|v| v as f32), direction);
        assert_eq!(
            wgsl_vec3(include_str!("vat.wgsl"), "SUN").map(|v| v as f32),
            direction
        );
        assert!(building.contains("max(dot(SUN, n), 0.0) * material_diffuse"));
        assert_eq!(crate::scene::SUN_DIR.to_array(), direction);
    }

    /// Первое поле `Position` файла источников — оно принадлежит `lights[0]`
    /// паттерна 0, тому самому `light0`, которым светит матч.
    fn light_ref_position(text: &str) -> [f64; 3] {
        let mut lines = text.lines().skip_while(|l| !l.contains("Position :"));
        lines.next().expect("строка Position");
        let mut out = [0.0f64; 3];
        for (i, key) in ["X", "Y", "Z"].into_iter().enumerate() {
            let line = lines.next().expect("компонента позиции");
            let (name, value) = line.split_once('=').expect("знак равенства");
            assert_eq!(name.trim(), key, "порядок компонент в light.ref");
            out[i] = value.trim().parse::<f64>().expect("число позиции");
        }
        out
    }

    /// Три числа константы `const ИМЯ: vec3<f32> = vec3<f32>(a, b, c);`.
    fn wgsl_vec3(src: &str, name: &str) -> [f64; 3] {
        let head = format!("const {name}: vec3<f32> = vec3<f32>(");
        let tail = src
            .split_once(head.as_str())
            .unwrap_or_else(|| panic!("в шейдере нет {name}"))
            .1;
        let body = tail.split_once(')').expect("закрывающая скобка").0;
        let mut out = [0.0f64; 3];
        for (i, part) in body.split(',').enumerate() {
            out[i] = part.trim().parse::<f64>().expect("число константы");
        }
        out
    }

    /// ЦЕНА ТОЧЕЧНОСТИ, посчитанная числом НА РЕАЛЬНОМ РАЗМЕРЕ КАРТЫ: источник
    /// стои́т в 20000 тайлах, и на масштабе карты он почти параллельный. `ndl`
    /// плоской земли = `H/|P − p|`; на карте умолчания 320 тайлов
    /// (`crates/sim/src/scenario.rs:1459`) он меняется на 0.00747 — 1.3 %
    /// диффуза, 1.40 байта на белом текселе, а на самой большой
    /// поддерживаемой, 640 (`crates/sim/src/zones.rs:882`), — на 0.01509, то
    /// есть 2.83 байта. Это же число закрывает вопрос «где карта относительно
    /// мирового нуля оригинала»: ответ стоит не больше 3 байт худшим случаем,
    /// и наш ноль (угол карты) годится. Имя теста историческое — оно от
    /// прежнего счёта на 256 тайлов (1.12 байта).
    #[test]
    fn ground_point_light_is_a_sub_byte_correction() {
        let p = wgsl_vec3(include_str!("ground.wgsl"), "SUN_POS");
        let ndl = |x: f64| p[1] / ((p[0] - x).hypot(p[1]));
        let at_zero = ndl(0.0);
        assert!(
            (at_zero - f64::from(crate::scene::SUN_DIR.y)).abs() < 1e-6,
            "в нуле карты ndl обязан совпасть с солнцем сцены"
        );
        // Карта умолчания — 320 тайлов, потолок поддерживаемых — 640; граница
        // берётся по ПОТОЛКУ, иначе тест зеленеет на заниженной карте.
        let swing_default = ndl(320.0) - at_zero;
        assert!(
            (0.0070..0.0080).contains(&swing_default),
            "разбег ndl по карте умолчания 320 тайлов {swing_default}"
        );
        let swing = ndl(640.0) - at_zero;
        assert!(
            (0.0145..0.0155).contains(&swing),
            "разбег ndl по самой большой карте 640 тайлов {swing}"
        );
        // Байты кадра: свет входит множителем к цвету блока (0..1), значит
        // худший случай — белый тексель и потолок света.
        let bytes = 255.0 * wgsl_const(include_str!("ground.wgsl"), "GROUND_DIFFUSE") * swing;
        assert!(bytes < 3.0, "разбег в байтах {bytes}");
    }

    /// PVL — свет считается В ВЕРШИНЕ: у оригинала фрагментник получает
    /// готовую сумму интерполянтом (`hf.pvl.sm.vert:38` -> `:17` фрагментника),
    /// и вернуть счёт в пиксель значит поменять Гуро на Фонга — на склоне
    /// это разные картинки.
    #[test]
    fn ground_light_is_computed_per_vertex() {
        let src = include_str!("ground.wgsl");
        let (vert, frag) = src
            .split_once(
                "
@fragment",
            )
            .expect("фрагментник");
        assert!(
            vert.contains("GROUND_DIFFUSE * max(dot(n, l), 0.0)"),
            "сумма ambient+diffuse обязана считаться в вершиннике"
        );
        assert!(
            !frag.contains("dot(n"),
            "во фрагменте свет по нормали больше не считается"
        );
        assert!(
            frag.contains("tex * in.light"),
            "фрагмент только домножает цвет на приехавший свет"
        );
    }
}
