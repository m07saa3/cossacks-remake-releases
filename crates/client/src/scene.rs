//! Визуальный слой M3: модели юнитов (VAT-крауд, см. render.rs и ADR-0010)
//! на root-entity агента A, трупы с death-анимацией, террейн с текстурой C3.
//!
//! Контракт агента A сохранён: у каждого юнита есть root-entity
//! ([`UnitRoot`]) с ФИНАЛЬНЫМ трансформом — позиция на плоскости земли
//! (y=0) и yaw вокруг Y («перёд» — −Z); здесь меняется только содержимое
//! детей. Ребёнок-визуал: VAT-меш класса (MeshTag = слот инстанс-буфера)
//! либо диск-фолбэк, если модель класса не загрузилась; кольцо выделения —
//! у всех, «нос» направления — только у диска (модель показывает перёд
//! сама, а тёмный квад у ног модели читался как «тень квадратиком»).
//! Тени юнитов — настоящие shadow map солнца (см. render/vat_prepass.wgsl);
//! caster'ы за кругом видимой земли гасятся ([`sync_unit_shadows`]).
//!
//! Трупы — по записям `Interp::corpses`: death-цикл один раз (фаза — от
//! возраста записи, вариант смерти — от ключа), тело лежит на последнем
//! кадре и в конце срока уходит в землю (материал Opaque — фейд альфой
//! недоступен, уход вниз дешевле и смотрится в духе C3).

use crate::brushes::{self, Brush, BrushRes, BrushSettings, UNIT_BRUSH_TILES};
use crate::fow::FowRes;
use crate::game::{Game, NetRes};
use crate::input::SelRes;
use crate::render::{ClassVisual, VatRes};
use crate::{GameDirRes, GameEnt};
use bevy::image::{
    CompressedImageFormats, ImageAddressMode, ImageFilterMode, ImageSampler,
    ImageSamplerDescriptor, ImageType,
};
use bevy::light::{CascadeShadowConfig, CascadeShadowConfigBuilder, NotShadowCaster};
use bevy::mesh::MeshTag;
use bevy::prelude::*;
use bevy::tasks::{block_on, poll_once, AsyncComputeTaskPool, Task};
use client::logic::interp::CORPSE_FADE_SECS;
use importer::terrain::TileLayout;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

mod ships;
pub use ships::sync_shipyards;
mod masks;
mod smooth;
#[cfg(test)]
mod startup;

/// Диск-фолбэк крупнее тела (радиус пехоты 0.19 тайла — иначе не разглядеть).
const DISK_R_FACTOR: f32 = 1.8;
/// Высоты слоёв над землёй (борьба с z-fight на плоскости).
const Y_CORPSE: f32 = 0.01;
/// Кольцо принадлежности здания лежит ниже колец юнитов. Пятно выделения
/// прижато ближе к земле (`brushes.rs`, `BUILDING_SPOT_Y`).
pub const Y_BUILDING_BRUSH: f32 = 0.015;
const Y_RING: f32 = 0.02;
const Y_DISK: f32 = 0.04;
const Y_NOSE: f32 = 0.05;
/// Ступени фейда диска-трупа (квантуем в материалы, чтобы не плодить ассеты).
const CORPSE_FADE_BUCKETS: u8 = 8;
/// Труп уходит в землю в последние секунды жизни записи.
const CORPSE_SINK_SECS: f32 = 2.0;
const CORPSE_SINK_DEPTH: f32 = 0.7;

// Подъёма чёрного эмиссией материала земли здесь больше нет: свет земли
// переехал в собственный фрагментник `render/ground.wgsl` (кирпич N-P29),
// где считается в ГАММЕ, как у оригинала, а множитель кадра, контраст
// `0.95c + 0.025` и виньетка — в экранный проход `render/tone.rs` на ВЕСЬ
// кадр (кирпич N-C17b-1), как у оригинала в `data/shaders/tone`.

/// Направление НА солнце в мировых осях (Y вверх, камера смотрит вдоль −Z —
/// та же конвенция, что у оригинала: `data/cameras/default.cameras`,
/// Dir=(0,0,-1), Up=(0,1,0)). Значение — солнце МАТЧА на сгенерированной
/// карте (паттерн `light0` из `light.ref:13–15`): `(16629.392578125, 11111.4052734375, 0)`
/// после нормировки и округления до f32 = `(0.8314696, 0.55557024, 0)`,
/// высота 33.75°. Тени ложатся ВЛЕВО по экрану (−X) и вчетверо
/// длиннее редакторских (2.12·h против
/// 0.52·h). Решение владельца 2026-08-12: наш «редактор» — песочница матча,
/// значит светим как матч (спека `docs/spec/shadows.md` §3.5, §6.1).
/// То же направление у `sun` в `render/vat.wgsl` и у `SUN` в
/// `render/team_tint.wgsl` и `render/fog_veil.wgsl`.
pub const SUN_DIR: Vec3 = Vec3::new(0.831_469_6, 0.555_570_24, 0.0);

/// Запас дальней границы каскадов солнца сверх глубины ВИДИМОЙ земли, тайлы.
///
/// Сама граница не выбирается на глаз, а считается по НИЖНЕЙ точке рельефа
/// карты: `camera::visible_ground_depth(HEIGHT_MAX, relief.low)`. Земля у нас
/// не плоская — глаз стои́т на 58 от нуля (`camera.cfg SphereHeight`), а дно
/// оврага лежит на −2.964 (`cRavineHeight`, `sim::map::consts`), дно воды до
/// −4.95, и чем ниже земля, тем дальше уходит её видимый край: 128.97 тайла
/// на плоскости, 135.57 над оврагом, 139.98 над водой. За последним каскадом
/// Bevy теней не рисует ВОВСЕ, поэтому промах здесь — потерянная полоса теней
/// у верхней кромки кадра (ошибка круга 1, `perf-plan.md` §10.10).
const SHADOW_DEPTH_MARGIN: f32 = 4.0;

/// Границы теневого объёма солнца по ТЕКУЩЕЙ высоте камеры, тайлы: (ближняя,
/// дальняя). Пересчитываются каждый кадр ([`sync_shadow_volume`]).
///
/// Обе границы — края ВИДИМОЙ земли, а не фрустума: ближе
/// `visible_ground_near` и дальше `visible_ground_depth` в кадре земли нет ни
/// при каком формате окна. Это и есть перенос `glOrtho` оригинала,
/// подогнанного под усечённую пирамиду камеры (`shadow-9tap.md` §5,
/// `LightDepth`): Bevy строит ортобокс по диагонали СРЕЗА фрустума
/// (`bevy_light-0.19.0/src/cascade.rs:284-287`), поэтому срез, обрезанный с
/// обеих сторон, прямо и есть мировой размер карты теней. Числа при
/// `relief = (0, 0)`: на `HEIGHT_MAX` срез 95.1..133.0 даёт диагональ 68
/// тайлов против 147 у среза от носа камеры, на высоте 38 — 49 против 147.
/// Мировой размер тексела и ширина полутени земли (шаг девяти тапов
/// `1/512` в UV карты, то есть `диаметр/256` в тайлах) падают ровно во
/// столько же раз.
///
/// Запас [`SHADOW_DEPTH_MARGIN`] отступает в ОБЕ стороны. Дальний край —
/// потерянная полоса теней у верхней кромки кадра, если недобрать; ближний —
/// то, что стои́т на земле у нижней кромки и оттого ближе её края. Caster'у
/// перед ближней плоскостью Bevy тень сохраняет (глубина в шадоу-пассе
/// зажимается, а не режется: `bevy_pbr::prepass` `unclipped_depth`), да и
/// ортобокс — КВАДРАТ со стороной в диагональ среза, то есть шире самого
/// среза; запаса в четыре тайла хватает с большим избытком.
fn shadow_volume(height: f32, relief: (f32, f32)) -> (f32, f32) {
    if !crate::perfprobe::shadow_volume_fit() {
        // Рычаг замера `CR_SHADOW_FIT=0`: объём, как он считался до N-C75 —
        // от носа камеры до края земли на исходном потолке зума.
        // При расширенном отдалении дальняя граница следует текущей высоте.
        let far =
            crate::camera::visible_ground_depth(height.max(crate::camera::HEIGHT_MAX), relief.0)
                + SHADOW_DEPTH_MARGIN;
        return (0.1, far);
    }
    let far = crate::camera::visible_ground_depth(height, relief.0) + SHADOW_DEPTH_MARGIN;
    let near = crate::camera::visible_ground_near(height, relief.1) - SHADOW_DEPTH_MARGIN;
    // Порядок границ важнее их точности: `CascadeShadowConfigBuilder` на
    // `near >= far` роняет сборку `assert`ом, а сойтись они могут только на
    // рельефе выше камеры, которого у нас не бывает.
    (near.clamp(0.1, far - SHADOW_DEPTH_MARGIN), far)
}

/// Каскадов теневой карты — ОДИН, как у оригинала.
///
/// У оригинала карта теней ровно одна: `ShadowIndex = 0` (`light.ref:52`), одна
/// `gl_TextureMatrix[3]` на все классы шейдеров, одна пара полей `+0xb4/+0xb8`
/// у объекта карты (`GetShadowMapSize` @ `0x006ac44c`; разбор —
/// `docs/spec/shadow-9tap.md` §5). Число здесь не настройка качества: шаг
/// девяти тапов задан в ТЕКСЕЛЯХ карты (`1/shadowSize` у объектов,
/// `1/512` у земли), и при двух каскадах разного мирового масштаба тот же шаг
/// даёт по разные стороны их границы разную ширину полутени — скачок
/// мягкости поперёк экрана, которого в оригинале нет.
const SUN_CASCADES: usize = 1;

/// Во сколько раз тень длиннее высоты предмета: солнце [`SUN_DIR`] стои́т на
/// высоте 0.5556 при вылете 0.8315, то есть `0.8315/0.5556 = 1.4966`.
pub const SHADOW_PER_HEIGHT: f32 = 1.496_6;

/// Добавка к кругу теневых caster'ов сверх длины тени, тайлы: собственный
/// радиус юнита и слой на неточность интерполяции.
const SHADOW_CASTER_SLACK: f32 = 1.0;

/// Гистерезис возврата тени, тайлы: гасим за `radius + margin + HYST`,
/// возвращаем внутри `radius + margin`. Без него юнит на самой границе
/// круга дёргал бы `NotShadowCaster` каждый кадр — а это смена архетипа.
const SHADOW_CASTER_HYST: f32 = 4.0;
/// Тон тени оригинала: ShadowBlendingDiffuse = 140,140,140
/// (`data/env/colors/*.palette`, `colors.lib` statictables[0]) — шейдеры
/// домножают на него цвет затенённого пикселя (`color.xyz *= shadowColor.xyz`
/// в gr.pvl.smx1.frag и unit.smx3.id8.frag), то есть тень = 0.549 от света.
///
/// Пара ambient/солнце ниже даёт ровно этот тон НА ЭКРАНЕ: замер кадра —
/// затенённая трава 76, освещённая 141, отношение 0.54. Считать долю в
/// люксах бессмысленно: у нас физический PBR, у оригинала — fixed-function GL
/// прямо в 8-битный кадр, так что калибровка — по пикселям.
///
/// Абсолютная величина пары — ЭКСПОЗИЦИЯ травы (отношение внутри пары держит
/// тон тени и здесь не меняется: 142/5673 = 300/12000 = 0.025). Прежние
/// 300/12000 давали при выключенном тонемаппере отклик земли `out = 2.13·tex`
/// в линейных единицах, нужен `1.08·tex` — замер двумя итерациями
/// (150/6000 → медиана (84, 90, 39) при цели (81, 87, 36)).
pub const AMBIENT_BRIGHTNESS: f32 = 141.8;
const SUN_ILLUMINANCE: f32 = 5_673.0;

/// Root-entity юнита (агент A): визуал — только дети.
#[derive(Component)]
pub struct UnitRoot;

/// Ключ кэша StandardMaterial-ов (диски-фолбэки + сервисные).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum MatKey {
    /// kind: 0 melee, 1 ranged, 2 officer, 3 drummer. Диск hp НЕ показывает:
    /// в C3 такой индикации нет (решение владельца 2026-08-12).
    Unit {
        owner: u8,
        kind: u8,
    },
    Corpse {
        owner: u8,
        fade_bucket: u8,
    },
    Nose,
    Ground,
    Block,
}

/// Чем нарисовано тело юнита.
#[derive(Clone, Copy)]
enum Body {
    /// VAT-меш класса; слот в инстанс-буфере батча стабилен до despawn.
    Vat {
        class: u16,
        slot: u32,
    },
    Disk {
        disk: Entity,
        mat: MatKey,
    },
}

#[derive(Clone, Copy)]
struct UnitEnt {
    root: Entity,
    generation: u32,
    /// Кисть под юнитом; None — копии игры нет и текстур кистей взять негде.
    ring: Option<Entity>,
    /// Текущая кисть — материал и видимость меняем только на её смене
    /// (`None` — кисть погашена, как `visible := False` у оригинала).
    ring_brush: Option<Brush>,
    body: Body,
    /// Юнит показан (не спрятан туманом) — переставляем только на смене.
    shown: bool,
    /// Сущность СМЕННОЙ части (инструмент крестьянина): одна на юнита, меш и
    /// материал ей подменяются при смене инструмента. None — у класса
    /// вариантных частей нет.
    tool: Option<Entity>,
    /// Показанный сейчас вариант инструмента (None — инструмент скрыт).
    tool_shown: Option<u32>,
    /// Юнит сейчас рисуется в shadow map (кирпич N-P16). Новорождённый
    /// caster'ом заводится всегда, а [`sync_unit_shadows`] на следующем кадре
    /// погасит его, если он далеко: лишний кадр в теневом проходе дешевле
    /// лишнего аргумента в `sync_units`.
    casts: bool,
}

#[derive(Clone, Copy)]
enum CorpseEnt {
    Vat { ent: Entity, class: u16, slot: u32 },
    Disk { ent: Entity, bucket: u8 },
}

impl SceneRes {
    /// Земля залита (или её заменил плоский квадрат) — картинка партии
    /// собрана. По этому признаку гаснет экран загрузки
    /// ([`crate::loading`]): ровно он закрывает «чёрный провал» первых
    /// ~0.3 с, которым оплачен кирпич N-P20 (`perf-plan.md` §10.8).
    pub fn ground_ready(&self) -> bool {
        matches!(self.ground, GroundStage::Done)
    }

    pub fn units_ready(&self) -> bool {
        !self.deferred_units
    }

    /// У готового класса ещё могут оставаться диски до следующей порции.
    /// Диски класса Failed окончательны и не задерживают измерение.
    #[cfg(test)]
    pub(crate) fn pending_replacements(&self, game: &Game, vat: &VatRes) -> usize {
        self.ents
            .iter()
            .zip(&game.interp.curr)
            .filter(|(ent, v)| {
                ent.is_some_and(|e| matches!(e.body, Body::Disk { .. }))
                    && matches!(
                        vat.classes.get(v.class as usize),
                        Some(ClassVisual::Ready(_))
                    )
            })
            .count()
    }
}

/// Поле высот карты для ПОСАДКИ объектов на землю.
///
/// У оригинала это не забота скрипта, а свойство объекта: `AutoOffset = True`
/// плюс `OffsetCollideOption = ocoTerrain` (`ref/refenv.prop:293-294`,
/// `ref/refmountain.prop:264-265`, `ref/refbuilding.prop:292-293`,
/// `ref/refunit.prop:290-291`) — движок сам сажает объект на рельеф лучом
/// вниз (`SetTerrainRayCastPrecison(1e-7)`, `init.script:101`;
/// `docs/spec/terrain-relief.md` §3.11). Наклона по нормали склона при этом
/// НЕТ: `RandomPitchAngle`/`DefaultPitchAngle` нулевые во всех шаблонах
/// поставки (`refmountain.prop:235-243`), юнит и дерево на склоне стоят
/// вертикально.
///
/// Ресурс заводится на матч (`main::game_enter`) и заполняется в
/// [`setup_field`] тем же полем, по которому строится меш земли, — иначе
/// объект сел бы не на ту поверхность, которую видно.
#[derive(Resource, Default)]
pub struct ReliefRes(pub Option<Arc<crate::render::water::HeightField>>);

impl ReliefRes {
    /// Высота земли под точкой мира сима, тайлы. Поля нет (меню, сценарная
    /// карта до заливки) — ноль, то есть прежняя плоскость.
    ///
    /// Билинейная выборка того же поля, что легло в вершины меша земли: на
    /// клетке меш линеен по треугольнику, а не билинеен, и внутри клетки
    /// расхождение доходит до четверти перепада клетки — для посадки объекта
    /// это доли сантиметра, а вот брать высоту ближайшей вершины нельзя, там
    /// ступенька в целую клетку.
    pub fn y(&self, x: f32, y: f32) -> f32 {
        self.0.as_ref().map_or(0.0, |hf| hf.at(x, y))
    }
}

#[derive(Resource, Default)]
pub struct SceneRes {
    ground_spawned: bool,
    /// Те же визуальные воронки, что были вычтены из меша земли.
    pub(crate) ground_pits: Option<crate::envnodes::DepositPits>,
    /// Устанавливается вместе с рельефной землёй. На плоской карте не нужен.
    pub(crate) fog_surface: Option<Handle<Mesh>>,
    /// Стадия разбора земли вне потока кадра (кирпич N-P20).
    ground: GroundStage,
    /// Слот юнита (индекс в interp.curr) → его entities.
    ents: Vec<Option<UnitEnt>>,
    /// На входе в большую партию часть корней собирается под заставкой.
    first_batch: Option<std::time::Instant>,
    deferred_units: bool,
    corpse_ents: HashMap<u64, CorpseEnt>,
    shipyards: HashMap<sim::BuildingId, ships::Stage>,
    wrecks: HashMap<u64, ships::Stage>,
    ramps: HashMap<sim::UnitId, ships::Ramp>,
    mat_cache: HashMap<MatKey, Handle<StandardMaterial>>,
    /// Крайние высоты рельефа карты (низ, верх), тайлы — из поля высот
    /// (`HeightField::range`). У сухой сценарной карты `(0, 0)`. По низу
    /// считаются и граница каскадов, и круг теневых caster'ов.
    relief: (f32, f32),
    /// Длина тени класса, тайлы: `(высота AABB − низ рельефа) · 1.4966`.
    /// Заполняется лениво по классу; `0` — ещё не спрашивали.
    shadow_reach: Vec<f32>,
    /// Меши по классу (радиус класса запечён в меш).
    disk_mesh: HashMap<u16, Handle<Mesh>>,
    nose_mesh: Option<Handle<Mesh>>,
}

fn kind_of(sids: &[String], class: u16, ranged: bool) -> u8 {
    match sids.get(class as usize).map(String::as_str) {
        Some("officer") => 2,
        Some("drummer") => 3,
        _ if ranged => 1,
        _ => 0,
    }
}

/// Палитра дисков-фолбэков (как battle-viewer). Яркость от hp НЕ зависит:
/// в оригинале диск hp не индицирует (решение владельца 2026-08-12).
fn unit_color(owner: u8, kind: u8) -> Color {
    let (r, g, b) = match (kind, owner) {
        (2, 0) => (0.85, 0.95, 1.00),
        (2, _) => (1.00, 0.95, 0.75),
        (3, 0) => (0.55, 0.90, 1.00),
        (3, _) => (1.00, 0.80, 0.55),
        (1, 0) => (0.45, 0.80, 1.00),
        (1, _) => (1.00, 0.72, 0.30),
        (_, 0) => (0.25, 0.50, 1.00),
        _ => (1.00, 0.32, 0.22),
    };
    Color::srgb(r, g, b)
}

/// Состояние юнита для выбора кисти (`brushes::Ctx`): свой/союзник/враг, факт
/// выделения и «рождается ли». Юнит — не здание и не стена, поэтому остальные
/// поля контекста нулевые.
///
/// `birth` — юнит идёт коридором выхода из своего здания ([`sim::birth`]).
/// `visible := not essential_birth` (`gui.script:3399`) гасит под ним кисть
/// целиком: пока он не вышел из ворот, кольца под ним нет — ни синего, ни
/// золотого. Тем же полем гасится кисть под фундаментом, только там
/// «рождение» — это недострой.
///
/// Наблюдателя нет (`play_side() = None`, реплей/наблюдение) — все чужие, но
/// не враги: кольцо серо-белое `highlight.ally`.
fn unit_ctx(game: &Game, owner: u8, selected: bool, birth: bool) -> brushes::Ctx {
    let (own, enemy) = brushes::relation(game, owner);
    brushes::Ctx {
        birth,
        ..brushes::Ctx::unit(own, selected, enemy)
    }
}

/// Кисть юнита: выделенный свой > свой > союзник (по команде) > враг.
///
/// Кисть есть под КАЖДЫМ юнитом, а не только под выделенным
/// (`gui.script:3390-3470`, решение владельца §24.1): синее кольцо
/// принадлежности всегда, золотое — только у выделенных. `None` — кисти нет
/// вовсе (глобальный выключатель «Подсветка воинов»).
fn unit_brush(
    game: &Game,
    settings: brushes::BrushSettings,
    owner: u8,
    selected: bool,
    birth: bool,
) -> Option<Brush> {
    settings.brush(unit_ctx(game, owner, selected, birth))
}

fn corpse_color(owner: u8, fade_bucket: u8) -> Color {
    let (r, g, b) = if owner == 0 {
        (0.30, 0.36, 0.50)
    } else {
        (0.50, 0.36, 0.30)
    };
    let a = 0.8 * (1.0 - fade_bucket as f32 / CORPSE_FADE_BUCKETS as f32);
    Color::srgba(r, g, b, a)
}

fn material(
    scene: &mut SceneRes,
    materials: &mut Assets<StandardMaterial>,
    key: MatKey,
) -> Handle<StandardMaterial> {
    if let Some(h) = scene.mat_cache.get(&key) {
        return h.clone();
    }
    let mat = match key {
        MatKey::Unit { owner, kind } => StandardMaterial {
            base_color: unit_color(owner, kind),
            unlit: true,
            ..default()
        },
        MatKey::Corpse { owner, fade_bucket } => StandardMaterial {
            base_color: corpse_color(owner, fade_bucket),
            unlit: true,
            alpha_mode: AlphaMode::Blend,
            ..default()
        },
        MatKey::Nose => StandardMaterial {
            base_color: Color::srgb(0.05, 0.06, 0.05),
            unlit: true,
            ..default()
        },
        MatKey::Ground => StandardMaterial {
            base_color: Color::srgb(0.18, 0.22, 0.14),
            unlit: true,
            ..default()
        },
        MatKey::Block => StandardMaterial {
            base_color: Color::srgb(0.35, 0.33, 0.30),
            unlit: true,
            ..default()
        },
    };
    let h = materials.add(mat);
    scene.mat_cache.insert(key, h.clone());
    h
}

fn disk_mesh(
    scene: &mut SceneRes,
    meshes: &mut Assets<Mesh>,
    class: u16,
    radius: f32,
) -> Handle<Mesh> {
    scene
        .disk_mesh
        .entry(class)
        .or_insert_with(|| meshes.add(Circle::new(radius * DISK_R_FACTOR)))
        .clone()
}

fn nose_mesh(scene: &mut SceneRes, meshes: &mut Assets<Mesh>) -> Handle<Mesh> {
    scene
        .nose_mesh
        .get_or_insert_with(|| meshes.add(Rectangle::new(0.14, 0.30)))
        .clone()
}

/// Атлас альфа-масок стыка блоков в текстуру: белизна картинки становится
/// АЛЬФОЙ (`hf.pvl.smx3.frag:14` берёт из маски именно альфу).
///
/// Фильтрация ТОЧЕЧНАЯ в обе стороны и без мипов — как велит материал
/// маски `data/terrain/ref/reftilealpha.mat:32-33` (`magfilter = maNearest`,
/// `minfilter = miNearest`; там же `:30` `image = …\alpha.bmp`, `:31`
/// `imagealpha = tiaAlphaFromIntensity`, `:35` `textureformat = tfAlpha`).
/// Прежний линейный фильтр объяснялся тем, что «крупу носит текстура блока, а
/// не маска», и материалу оригинала противоречил (кирпич N-C116): край маски
/// у оригинала ступенчатый, а мягкость стыка — в самом рваном рисунке
/// градиента `alpha.bmp`. `mipmap_filter` тоже `Nearest`, чтобы сглаживание
/// не вернулось с чёрного хода (мипов у картинки нет, но описатель общий).
fn ground_mask_atlas(game_dir: &std::path::Path) -> Option<Image> {
    let bmp = importer::terrain::alpha_atlas(game_dir)?;
    // Картинка серая: альфа = красный канал, цвет белый.
    let mut data = Vec::with_capacity(bmp.rgba.len());
    for px in bmp.rgba.chunks_exact(4) {
        data.extend_from_slice(&[255, 255, 255, px[0]]);
    }
    let mut image = Image::new(
        bevy::render::render_resource::Extent3d {
            width: bmp.width,
            height: bmp.height,
            depth_or_array_layers: 1,
        },
        bevy::render::render_resource::TextureDimension::D2,
        data,
        bevy::render::render_resource::TextureFormat::Rgba8Unorm,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ground_mask_sampler());
    Some(image)
}

/// `reftilealpha.mat:32–37`: точечная фильтрация и twBoth, в том числе при UV=1.
fn ground_mask_sampler() -> ImageSamplerDescriptor {
    ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Nearest,
        min_filter: ImageFilterMode::Nearest,
        mipmap_filter: ImageFilterMode::Nearest,
        ..default()
    }
}

/// Террейн-текстура C3 по имени БЛОКА тайлов: `grass1` — летняя трава
/// (набор `Summer`, `DefaultIndex = 0`, `terrain.presets:2-6`, `tiles.mat:1-5`),
/// `sandsea1/5/6` — дно и пляж у воды (`tiles.mat:386+`, выбор блока —
/// [`crate::render::water::shore_tile`]).
///
/// Фильтрация — как в `data/terrain/ref/reftile.mat:32-33`: **`magfilter =
/// maNearest`**, `minfilter = miNearestMipmapLinear`, то есть при увеличении
/// тексел показывается БЕЗ сглаживания (отсюда крупная «крупа» травы
/// оригинала), а между мип-уровнями идёт линейный переход. Прежний дефолтный
/// линейный сэмплер и был причиной «у нас однороднее»: σ яркости 4.91 против
/// 7.74 у оригинала (спека §4.2, §4.5).
fn decode_ground_texture(game_dir: &std::path::Path, block: &str, winter: bool) -> Option<Image> {
    // Зимой блок зовётся иначе (`grass1` -> `grass1_winter`,
    // `texturemap.inc:525-526`), и его картинка лежит НЕ под своим именем:
    // `grass1_winter` — это `winter10.dds` (`tiles.mat:454-455`). Поэтому имя
    // блока разрешается через `.mat`, как это делает движок; запасной путь
    // `<блок>.dds` остаётся на случай, когда `.mat` не прочитался.
    let name = terrain_block_name(block, winter);
    let path = client::logic::season::tile_texture(game_dir, &name).unwrap_or_else(|| {
        game_dir
            .join("data")
            .join("terrain")
            .join("tiles")
            .join("textures")
            .join(format!("{name}.dds"))
    });
    let bytes = std::fs::read(&path)
        .map_err(|e| warn!("террейн {} не читается: {e}", path.display()))
        .ok()?;
    let image = Image::from_buffer(
        &bytes,
        ImageType::Extension("dds"),
        CompressedImageFormats::all(),
        true,
        ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::ClampToEdge,
            address_mode_v: ImageAddressMode::ClampToEdge,
            // `magfilter = maNearest`, `minfilter = miNearestMipmapLinear`
            // (`reftile.mat:32-33`): тексел показывается БЕЗ сглаживания —
            // отсюда «крупа» травы оригинала, — но мип-пирамида работает.
            mag_filter: ImageFilterMode::Nearest,
            min_filter: ImageFilterMode::Nearest,
            mipmap_filter: ImageFilterMode::Linear,
            // Ограничения на уровень мипа больше нет: клетки атласа лежат в
            // том же порядке, что клетки карты (см. `tile_uv`), поэтому
            // смешивание соседних клеток на дальних мипах — правильное, а не
            // «залезание в чужой вариант».
            ..default()
        }),
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    )
    .map_err(|e| warn!("террейн {} не декодируется: {e}", path.display()))
    .ok()?;
    Some(image)
}

fn terrain_block_name(block: &str, winter: bool) -> String {
    if winter {
        client::logic::season::winter_block(block)
    } else {
        block.to_owned()
    }
}

/// Узор сообщает летнее имя. Для UV и для самой DDS нужен один и тот же
/// сезонный блок: например, test11 и test11_winter имеют разные сетки.
#[derive(Default)]
struct GroundAtlases {
    layouts: BTreeMap<String, TileLayout>,
    winter: bool,
}

impl GroundAtlases {
    fn layout(&self, block: &str) -> TileLayout {
        self.layouts
            .get(&terrain_block_name(block, self.winter))
            .copied()
            .unwrap_or_default()
    }
}

/// N-C124. В tsDouble обе оси берут остаток по Rows (0x813235–88),
/// а знаменатели разные (0x544274–8b). TileSize сокращается. Индекс
/// строки карты растёт вниз: сборщик читает её как height − y
/// (0x812f81–a6, 0x812fca), тогда как вариант берёт по самому y.
/// Порядок углов 3−i (0x812b14–4b, 0x8132ac–c3) обращает T внутри
/// выбранной клетки. Поэтому нижний край совпадает с верхом следующей.
fn tile_uv(layout: TileLayout, tx: u32, ty: u32, height: u32) -> ([f32; 2], [f32; 2]) {
    let x = (tx % layout.rows) as f32;
    let y = ((height - ty) % layout.rows) as f32;
    let (rows, cols) = (layout.rows as f32, layout.cols as f32);
    ([x / rows, (y + 1.) / cols], [(x + 1.) / rows, y / cols])
}

/// Меш земли: по квадрату на КЛЕТКУ карты, каждой — свой вариант атласа.
///
/// Раньше здесь лежал один `Plane3d` на всю карту с `uv_transform` (одна
/// текстура на 8 тайлов): атлас читался бесшовной картинкой, детали были
/// вдвое мельче и размыты, а рисунок повторялся с периодом 8 тайлов.
///
/// `pits` — воронки залежей: под ними земля локально продавливается на глубину
/// чаши ([`crate::envnodes::DepositPits`]). Это КЛИЕНТСКАЯ правка картинки,
/// разрешённая решением владельца «Рельеф-1»: рельеф в сим не копается (у
/// паттернов залежей поле высот нулевое), но без ямы наша сплошная плоскость
/// срезает всю каменную укладку воронки — 69 % её видимой сверху площади лежит
/// ниже нуля, и от залежи остаётся травяной ободок с трещинами.
/// Запас к радиусу ямы, при котором клетка земли ещё дробится: полдиагонали
/// клетки, чтобы яма не срезалась углом соседнего целого квадрата.
const PIT_TILES: f32 = 0.75;

pub(crate) fn ground_subdiv(pits: &crate::envnodes::DepositPits, x: f32, z: f32) -> u32 {
    if pits.near(x + 0.5, z + 0.5, PIT_TILES) {
        PIT_SUBDIV
    } else {
        1
    }
}
/// На сколько частей по стороне дробится такая клетка. 8 = шаг 1/8 тайла
/// (0.4 модельной единицы воронки): борт чаши от радиуса 5 до 6 модельных
/// единиц ложится на 2–3 четырёхугольника, а не на один.
pub const PIT_SUBDIV: u32 = 8;

/// Сторона ПРОСТРАНСТВЕННОГО КУСКА меша земли в клетках.
///
/// Земля резалась по одному мешу на слой во всю карту, и `Aabb` такого меша
/// (его считает `bevy_camera::visibility::calculate_bounds`, `visibility/mod.rs:557`)
/// накрывал карту целиком: отсечению по пирамиде
/// (`check_visibility_cpu_culling`/`_gpu_culling`, там же `:748` и `:884`)
/// снимать было нечего, и вся геометрия карты доезжала до клиппера
/// (`perf-plan.md` §10.11: 758 тыс. вершин, из 425 тыс. треугольников на
/// входе клиппера наружу выходили 103 тыс.). Кусок 32×32 разбивает карту
/// 320×320 на 100 частей; след кадра при максимальном отдалении ≈ 40×40
/// клеток, то есть в кадре живут 4–9 кусков.
///
/// Граница куска идёт по ЦЕЛЫМ клеткам: слой и маска — свойства клетки, а
/// вершины на границе соседние куски считают по одному и тому же полю
/// `vgrid`, поэтому шва не появляется (тест
/// `chunk_border_shares_the_relief_without_a_seam`).
pub(crate) const GROUND_CHUNK: u32 = 32;

/// Базовый узор земли: две нарисованные картинки оригинала плюс набор блоков
/// сезона, из которого берётся имя по индексу.
///
/// Это последний из трёх проходов покраски земли (`generatemap.inc:775-798`)
/// и главный по виду: правило уклона трогает только склоны, а узор красит всю
/// равнину — 50.3 % `grass1`, 19.3 % `test8`, 10.6 % `test7` и ещё девять
/// блоков пятнами с медианой в две клетки. Разбор — `docs/spec/ground-texture.md`
/// §3.5, замер — `docs/spec/revision-mapgen-vs-sim.md` §3.7.
pub struct GroundBase {
    /// Имена блоков набора по порядковому номеру (`terrain.presets`).
    blocks: Vec<String>,
    pattern: importer::terrain::GroundPattern,
    transitions: Vec<importer::terrain::SmoothGroup>,
}

impl GroundBase {
    /// Блок клетки по узору. `None` — клетка вне квадрата картинки, индекс
    /// нулевой (та же трава) или блока с таким номером в наборе нет
    /// (`if (tile<>'')`, `loadtextureterrainfrombitmap.inc:40`).
    ///
    /// `h` — высота ВЕРШИНЫ клетки: по ней выбирается картинка,
    /// `GetHeightData(realx, realy) < cLowHeight` → `tile_lowground`, иначе
    /// `tile_highground` (`:25-29`).
    fn block(&self, tx: u32, ty: u32, h: f32) -> Option<&str> {
        // Цикл оригинала — `for y := 0 to Min(GetMapHeight, height)`
        // (`:18-19`): на карте крупнее картинки красится только квадрат
        // 321×321 в левом верхнем углу, остальное остаётся травой.
        if tx > self.pattern.w || ty > self.pattern.h {
            return None;
        }
        let i = self
            .pattern
            .index(tx, ty, h >= importer::terrain::LOW_HEIGHT) as usize;
        if i == 0 {
            return None; // индекс 0 = `grass1`, замены нет
        }
        let name = self.blocks.get(i)?;
        if name.is_empty() {
            return None;
        }
        Some(name.as_str())
    }

    /// Порядковый номер блока в наборе (`terrain.presets`) — тот самый
    /// индекс, который движок пишет в угол клетки (`SetTileIndex`) и по
    /// которому сортирует слои клетки (см. [`ground_meshes`]).
    fn index_of(&self, name: &str) -> Option<u32> {
        self.blocks.iter().position(|b| b == name).map(|i| i as u32)
    }
}

/// Узор и набор блоков из копии игры. `None` — файлов нет (карта останется
/// травой, как до переноса N-C57).
fn ground_base(dir: &std::path::Path) -> Option<GroundBase> {
    let pattern = importer::terrain::ground_pattern(dir)?;
    let blocks = importer::terrain::preset_blocks(dir, importer::terrain::SUMMER);
    if blocks.is_empty() {
        warn!("земля: набор блоков `terrain.presets` не прочитан — узор не кладём");
        return None;
    }
    Some(GroundBase {
        blocks,
        pattern,
        transitions: importer::terrain::smooth_groups(dir),
    })
}

/// Слой земли ОДНОГО КУСКА карты: блок текстур, меш, признак верхнего слоя
/// (с маской стыка), ранг блока и адрес куска.
pub struct GroundLayer<'a> {
    block: &'a str,
    count: usize,
    mesh: Mesh,
    /// Верхний слой: рисуется поверх нижнего и режется альфа-маской углов.
    masked: bool,
    /// Позиция блока в порядке набора (`terrain.presets`) среди блоков этой
    /// карты: 0 — тот, что ложится первым. Ключ порядка прозрачных слоёв,
    /// см. [`ground_layer_bias`]; у обоих слоёв блока он один.
    rank: u32,
    /// Адрес куска в клетках [`GROUND_CHUNK`]: (столбец, строка).
    chunk: (u32, u32),
}

/// Ключ сортировки прозрачного слоя земли по рангу его блока.
///
/// `depth_bias` у Bevy 0.19 — НЕ сдвиг глубины, а слагаемое к расстоянию, по
/// которому сортируется прозрачная очередь. `AlphaMode::Blend` уводит материал
/// в `RenderPhaseType::Transparent` (`bevy_pbr/src/material.rs:1686-1689`), и
/// ветка этой фазы кладёт bias в `TransparentSortingInfo3d::Sorted`
/// (`material.rs:1319-1341`, само поле — `:1340`; в ветке `Transmissive`
/// `:1219-1250` стоит побуквенно та же строка `:1240` — не перепутать), а
/// `sort_distance` складывает его с расстоянием до ЦЕНТРА меша
/// (`bevy_core_pipeline/src/core_3d/mod.rs:485-492`); `DepthBiasState`
/// пайплайна при этом нулевой. Очередь сортируется ПО ВОЗРАСТАНИЮ, и
/// расстояние растёт К КАМЕРЕ (`core_3d/mod.rs:427`) — значит слой уходит тем
/// раньше, чем более отрицателен его bias.
///
/// Пока земля была одним мешем на слой, годилась любая константа: центры всех
/// слоёв совпадали (центр карты) и решал только знак. У кусков центры
/// разъезжаются, и шаг между рангами обязан перекрыть эту разницу — она не
/// больше диагонали куска (`√2·GROUND_CHUNK ≈ 45` при шаге `4·GROUND_CHUNK =
/// 128`). Все значения отрицательны: земля обязана уйти раньше воды
/// (`render::water::WaterMaterial`, bias 0) и кистей.
fn ground_layer_bias(rank: u32, ranks: u32) -> f32 {
    -4.0 * GROUND_CHUNK as f32 * (ranks - rank) as f32
}

/// Меши земли по БЛОКАМ текстур, СЛОЯМИ — как кладёт землю оригинал, — и по
/// ПРОСТРАНСТВЕННЫМ КУСКАМ [`GROUND_CHUNK`] ради фрустум-отсечения.
///
/// Индекс блока живёт в ВЕРШИНЕ карты, а не в клетке: `SetTileIndex(i, j, t)`
/// пишет один индекс в угловые слоты всех четырёх соседних клеток
/// (`cossacks.exe` FUN_008326b8 @ 0x008326b8). Клетка поэтому смешивает до
/// четырёх блоков, и порядок слоёв у движка ЖЁСТКИЙ (FUN_0077beb8
/// @ 0x0077beb8, разбор кругa 2):
///
/// 1. из четырёх углов собирается список РАЗЛИЧНЫХ индексов;
/// 2. список сортируется по ВОЗРАСТАНИЮ индекса (пузырёк на месте,
///    `if (*pbVar6 < bVar1) swap`);
/// 3. первый слой (`local_20 == 0`) и одиночный блок клетки (`local_1c == 1`,
///    код углов `0xf`) рисуются СПЛОШНОЙ маской — это нижний, непрозрачный
///    слой клетки;
/// 4. каждый следующий ложится сверху с маской СВОИХ углов:
///    `код = ЛВ·8 + ПВ·4 + ЛН·2 + ПН` (в декомпиляте — `local_4c[0]` даёт 8,
///    `[2]` 4, `[1]` 2, `[3]` 1), клетку атласа даёт
///    [`importer::terrain::mask_cell`], ориентацию — [`mask_uv`], альфа
///    берётся по второму набору UV (`data/shaders/obj/hf.pvl.smx3.frag:13-14`).
///
/// Именно это и убирает «квадратики»: граница блоков идёт не по ребру клетки,
/// а по рваному краю маски. И именно ПОРЯДОК держит стык между соседними
/// клетками: маски атласа не покрывают клетку целиком, остаток везде
/// досматривает нижний слой, поэтому у двух соседних клеток нижний слой
/// обязан совпадать. Прежний выбор «блок большинства углов» этого не давал:
/// у соседей большинство разное, и на общем ребре сходились два разных
/// нижних слоя — оставалось прямое ребро по клетке (баг владельца 11).
///
/// ЧЕМ МЫ ОТСТУПАЕМ. Вариант маски оригинал хранит в самой клетке случайным
/// байтом (`FUN_008326b8`, запись `cell+4`); у нас его даёт хэш координат —
/// состояния карты в клиенте нет.
///
/// `hf` — поле высот карты: вершина меша садится на высоту вершины карты.
/// На сухих картах сценариев (`Map::open`) оно нулевое, и меш выходит тем же
/// плоским квадратом, что и раньше.
#[cfg(test)]
fn ground_meshes<'a>(
    hf: &crate::render::water::HeightField,
    pits: &crate::envnodes::DepositPits,
    rocky: &[bool],
    base: Option<&'a GroundBase>,
    atlases: &GroundAtlases,
) -> Vec<GroundLayer<'a>> {
    build_ground_meshes(hf, pits, rocky, base, atlases, None)
}

fn build_ground_meshes<'a>(
    hf: &crate::render::water::HeightField,
    pits: &crate::envnodes::DepositPits,
    rocky: &[bool],
    base: Option<&'a GroundBase>,
    atlases: &GroundAtlases,
    mut masks: Option<&mut masks::Masks>,
) -> Vec<GroundLayer<'a>> {
    let (w, h) = (hf.w, hf.h);
    let flat = hf.is_flat();
    // Блоки в порядке первого появления: у сухой карты он один.
    let mut blocks: Vec<&'a str> = vec![crate::render::water::TILE_GRASS];
    // Номер блока в наборе — ключ порядка слоёв клетки. Блока нет в наборе
    // (нет копии игры, чужое имя) — кладём его поверх всех известных.
    let mut order: Vec<u32> = vec![base
        .and_then(|b| b.index_of(crate::render::water::TILE_GRASS))
        .unwrap_or(0)];
    // Глубина вершины: максимум по всем воронкам (они не пересекаются, но
    // максимум дешевле проверки и не даёт двум ямам сложиться).
    let dip = |x: f32, y: f32| -> f32 { pits.dip(x, y) };
    // Высота вершины меша: рельеф карты минус воронка залежи.
    let hgt = |x: f32, y: f32| -> f32 {
        if flat {
            -dip(x, y)
        } else {
            hf.at(x, y) - dip(x, y)
        }
    };
    // Нормаль — по рельефу КАРТЫ, воронка залежи в неё не входит: у чаши своя
    // укладка камня, а её земляной ободок при плоских нормалях выглядит так
    // же, как выглядел до этой задачи (пакет П7 принят с ними).
    let nrm = |x: f32, y: f32| -> [f32; 3] {
        if flat {
            return [0.0, 1.0, 0.0];
        }
        let d = 0.5;
        let dx = hf.at(x - d, y) - hf.at(x + d, y);
        let dz = hf.at(x, y - d) - hf.at(x, y + d);
        let n = Vec3::new(dx, 2.0 * d, dz).normalize_or_zero();
        [n.x, n.y, n.z]
    };
    // Сначала только берег и камень. Крайняя вершина берёт правило крайней клетки.
    let terrain_block = |vx: u32, vy: u32| {
        let (tx, ty) = (vx.min(w.saturating_sub(1)), vy.min(h.saturating_sub(1)));
        if flat {
            crate::render::water::TILE_GRASS
        } else {
            let shore = crate::render::water::shore_tile(hf, tx as i32, ty as i32);
            // Порядок веток оригинала: сначала пляж, и только если клетка
            // не прибрежная — камень на непроходимом склоне
            // (`texturemap.inc:471-608`).
            if shore != crate::render::water::TILE_GRASS {
                shore
            } else if rocky.get((ty * w + tx) as usize).copied().unwrap_or(false) {
                crate::render::water::rock_tile(hf, tx as i32, ty as i32)
                    .unwrap_or(crate::render::water::TILE_GRASS)
            } else {
                crate::render::water::TILE_GRASS
            }
        }
    };
    // generatemap.inc:770–798. Сгладить перед заполнением узором.
    // Плоская карта полностью нулевая и не даёт ни одной замены.
    let smoothed = base
        .filter(|b| !flat && !b.transitions.is_empty())
        .map(|b| smooth::field(w, h, b, terrain_block));
    // Поле индексов по вершинам считается ОДИН раз: клетка спрашивает четыре
    // угла, соседние клетки делят вершины.
    let mut vgrid: Vec<usize> = Vec::with_capacity(((w + 1) * (h + 1)) as usize);
    for vy in 0..=h {
        for vx in 0..=w {
            let raw = match &smoothed {
                Some(grid) if vx < w && vy < h => grid[vgrid.len()],
                _ => terrain_block(vx, vy),
            };
            let block = if raw == crate::render::water::TILE_GRASS {
                base.and_then(|b| b.block(vx, vy, hf.vertex(vx as i32, vy as i32)))
                    .unwrap_or(raw)
            } else {
                raw
            };
            let bi = match blocks.iter().position(|b| *b == block) {
                Some(i) => i,
                None => {
                    blocks.push(block);
                    order.push(
                        base.and_then(|b| b.index_of(block))
                            .unwrap_or(u32::MAX - blocks.len() as u32),
                    );
                    blocks.len() - 1
                }
            };
            vgrid.push(bi);
        }
    }
    let at = |vx: u32, vy: u32| -> usize { vgrid[(vy * (w + 1) + vx) as usize] };
    // У массива до четырёх мешей на участок, по числу слоёв клетки.
    // Для раздельного пути нужен буфер на каждый блок участка.
    let (cw, ch) = (w.div_ceil(GROUND_CHUNK), h.div_ceil(GROUND_CHUNK));
    // Разрешаем имя один раз на блок. Маска UV1 остаётся общей для всех.
    let layouts: Vec<_> = blocks.iter().map(|name| atlases.layout(name)).collect();
    let nb = blocks.len();
    let bufs = if masks.is_some() {
        0
    } else {
        (cw * ch) as usize * nb
    };
    let mut combined = BTreeMap::<(usize, usize), MeshParts>::new();
    let mut used = vec![None; nb];
    let mut parts: Vec<MeshParts> = std::iter::repeat_with(MeshParts::default)
        .take(bufs)
        .collect();
    let mut over: Vec<MeshParts> = std::iter::repeat_with(MeshParts::default)
        .take(bufs)
        .collect();
    for ty in 0..h {
        for tx in 0..w {
            // Кусок клетки: граница режет карту по целым клеткам, поэтому все
            // слои одной клетки попадают в один и тот же кусок.
            let ci = ((ty / GROUND_CHUNK) * cw + tx / GROUND_CHUNK) as usize * nb;
            // Углы клетки: ЛВ, ПВ, ЛН, ПН — в том же порядке, в каком идут
            // биты кода маски ([`importer::terrain::mask_cell`]).
            let c = [
                at(tx, ty),
                at(tx + 1, ty),
                at(tx, ty + 1),
                at(tx + 1, ty + 1),
            ];
            let (layers, nl) = cell_layers(c, &order);
            let bottom = layers[0];
            let (x0, y0) = (tx as f32, ty as f32);
            // Клетка внутри чаши дробится: линейная грань в тайл шириной режет
            // угол ямы и вылезает сквозь воронку. Остальная карта — как была,
            // один четырёхугольник на клетку.
            let n = ground_subdiv(pits, x0, y0);
            let uv = tile_uv(layouts[bottom], tx, ty, h);
            if let Some(masks) = masks.as_deref_mut() {
                let p = combined.entry((ci / nb, nl)).or_default();
                let mask = (nl > 1).then(|| masks.uv(c, &layers[1..nl], mask_variant(tx, ty)));
                emit_cell(p, x0, y0, n, uv, mask, &hgt, &nrm);
                let mut ids = [0; 4];
                for (dst, &bi) in ids.iter_mut().zip(&layers[..nl]) {
                    *dst = *used[bi].get_or_insert_with(|| {
                        masks.blocks.push(blocks[bi].to_owned());
                        (masks.blocks.len() - 1) as u8
                    });
                }
                p.ids.resize(p.positions.len(), u32::from_le_bytes(ids));
                for (dst, &bi) in p.overlays.iter_mut().zip(&layers[1..nl]) {
                    let top = tile_uv(layouts[bi], tx, ty, h);
                    for sy in 0..n {
                        for sx in 0..n {
                            dst.extend_from_slice(&quad_uv(top, sx, sy, 1.0 / n as f32));
                        }
                    }
                }
                continue;
            }
            emit_cell(&mut parts[ci + bottom], x0, y0, n, uv, None, &hgt, &nrm);
            if nl > 1 {
                let variant = mask_variant(tx, ty);
                for &bi in &layers[1..nl] {
                    let uv = tile_uv(layouts[bi], tx, ty, h);
                    let mask = mask_uv(c, bi, variant);
                    emit_cell(&mut over[ci + bi], x0, y0, n, uv, Some(mask), &hgt, &nrm);
                }
            }
        }
    }
    let mut out = Vec::new();
    if masks.is_some() {
        for ((chunk, count), parts) in combined {
            out.push(GroundLayer {
                block: "array",
                count,
                mesh: parts.mesh(),
                masked: false,
                rank: 0,
                chunk: (chunk as u32 % cw, chunk as u32 / cw),
            });
        }
        return out;
    }
    // Слои отдаются ПО ВОЗРАСТАНИЮ номера в наборе — в том порядке, в каком
    // их кладёт движок: у одинаковых по глубине прозрачных мешей Bevy держит
    // порядок постановки, и маски двух блоков в одной клетке смешиваются так
    // же, как у оригинала. Позиция блока в этом порядке и есть его РАНГ:
    // куски одного блока разъезжаются по карте, и порядок их постановки
    // ничего уже не значит — за него отвечает [`ground_layer_bias`].
    let mut ord: Vec<usize> = (0..blocks.len()).collect();
    ord.sort_unstable_by_key(|&i| (order[i], i));
    for (rank, i) in ord.into_iter().enumerate() {
        let block = blocks[i];
        for masked in [false, true] {
            for cy in 0..ch {
                for cx in 0..cw {
                    let ci = (cy * cw + cx) as usize * nb + i;
                    let p = if masked {
                        &mut over[ci]
                    } else {
                        &mut parts[ci]
                    };
                    if p.indices.is_empty() {
                        continue;
                    }
                    out.push(GroundLayer {
                        block,
                        count: 0,
                        mesh: std::mem::take(p).mesh(),
                        masked,
                        rank: rank as u32,
                        chunk: (cx, cy),
                    });
                }
            }
        }
    }
    out
}

/// Слои клетки: РАЗЛИЧНЫЕ блоки её четырёх углов, отсортированные по
/// ВОЗРАСТАНИЮ номера в наборе (`cossacks.exe` FUN_0077beb8 @ 0x0077beb8).
/// Первый — нижний, непрозрачный слой клетки; остальные ложатся сверху с
/// маской своих углов. Возвращает массив и его длину (1…4).
///
/// Ключ сортировки — пара (номер в наборе, наш индекс блока): у блока не из
/// набора номера нет, и без второго ключа порядок зависел бы от того, в каком
/// порядке блоки встретились на карте.
fn cell_layers(c: [usize; 4], order: &[u32]) -> ([usize; 4], usize) {
    let mut layers = [0usize; 4];
    let mut n = 0usize;
    for &b in &c {
        if !layers[..n].contains(&b) {
            layers[n] = b;
            n += 1;
        }
    }
    layers[..n].sort_unstable_by_key(|&b| (order[b], b));
    (layers, n)
}

/// N-C117 §3.3. У верхнего слоя нет отступа (0x81333e–345). Сдвиг на две
/// вершины (0x81336a, 0x812c94–cb2) меняет местами противоположные углы.
/// Строки BMP уже переведены в порядок сверху вниз при декодировании.
fn mask_code(corners: [usize; 4], layer: usize) -> u8 {
    corners
        .into_iter()
        .fold(0u8, |m, b| (m << 1) | u8::from(b == layer))
}

fn mask_uv(corners: [usize; 4], layer: usize, variant: u8) -> ([f32; 2], [f32; 2]) {
    let code = mask_code(corners, layer);
    debug_assert!((1..15).contains(&code));
    let (cx, cy) = importer::terrain::mask_cell(code, variant);
    let cols = importer::terrain::ALPHA_COLS as f32;
    let rows = importer::terrain::ALPHA_ROWS as f32;
    (
        [(cx + 1) as f32 / cols, (cy + 1) as f32 / rows],
        [cx as f32 / cols, cy as f32 / rows],
    )
}

/// Вариант маски для клетки. Оригинал держит его в самой клетке случайным
/// байтом (`cossacks.exe` FUN_008326b8 @ 0x008326b8, запись `cell + 4`); у
/// нас состояния карты нет, поэтому вариант даёт хэш координат — картинка
/// одинакова у всех клиентов и переживает перезаход.
fn mask_variant(tx: u32, ty: u32) -> u8 {
    let h = tx.wrapping_mul(73_856_093) ^ ty.wrapping_mul(19_349_663);
    (h >> 16 & 1) as u8
}

fn quad_uv(r: ([f32; 2], [f32; 2]), sx: u32, sy: u32, step: f32) -> [[f32; 2]; 4] {
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let (u0, u1) = (
        lerp(r.0[0], r.1[0], sx as f32 * step),
        lerp(r.0[0], r.1[0], (sx + 1) as f32 * step),
    );
    let (v0, v1) = (
        lerp(r.0[1], r.1[1], sy as f32 * step),
        lerp(r.0[1], r.1[1], (sy + 1) as f32 * step),
    );
    [[u0, v0], [u1, v0], [u1, v1], [u0, v1]]
}

/// Один четырёхугольник клетки (или сетка `n×n` внутри чаши залежи) в буфер
/// слоя. `mask` — прямоугольник клетки атласа масок для второго набора UV.
#[allow(clippy::too_many_arguments)]
fn emit_cell(
    p: &mut MeshParts,
    x0: f32,
    y0: f32,
    n: u32,
    uv: ([f32; 2], [f32; 2]),
    mask: Option<([f32; 2], [f32; 2])>,
    hgt: &dyn Fn(f32, f32) -> f32,
    nrm: &dyn Fn(f32, f32) -> [f32; 3],
) {
    let step = 1.0 / n as f32;
    for sy in 0..n {
        for sx in 0..n {
            let (ax, ay) = (x0 + sx as f32 * step, y0 + sy as f32 * step);
            let (bx, by) = (ax + step, ay + step);
            let base = p.positions.len() as u32;
            for (px, pz) in [(ax, ay), (bx, ay), (bx, by), (ax, by)] {
                p.positions.push([px, hgt(px, pz), pz]);
                p.normals.push(nrm(px, pz));
            }
            p.uvs.extend_from_slice(&quad_uv(uv, sx, sy, step));
            if let Some(m) = mask {
                p.uvs2.extend_from_slice(&quad_uv(m, sx, sy, step));
            }
            // Обход по часовой стрелке при взгляде сверху (+Y).
            p.indices
                .extend_from_slice(&[base, base + 3, base + 2, base, base + 2, base + 1]);
        }
    }
}

/// Буферы одного блока текстур, пока меш собирается.
#[derive(Default)]
struct MeshParts {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    /// Второй набор UV — адрес коэффициентов стыка или исходной альфы.
    uvs2: Vec<[f32; 2]>,
    ids: Vec<u32>,
    overlays: [Vec<[f32; 2]>; 3],
    indices: Vec<u32>,
}

impl MeshParts {
    fn mesh(self) -> Mesh {
        let mut mesh = Mesh::new(
            bevy::mesh::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        if !self.ids.is_empty() {
            mesh.insert_attribute(crate::render::GROUND_IDS, self.ids);
        }
        if !self.uvs2.is_empty() {
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, self.uvs2);
        }
        for (attr, uv) in crate::render::GROUND_UV.into_iter().zip(self.overlays) {
            if !uv.is_empty() {
                mesh.insert_attribute(attr, uv);
            }
        }
        mesh.insert_indices(bevy::mesh::Indices::U32(self.indices));
        mesh
    }
}

/// Земля, разобранная вне потока кадра: меш блока и ДЕКОДИРОВАННАЯ, но ещё не
/// залитая в хранилище диффузка этого блока.
struct BakedGround {
    /// Ключ общего материала участка.
    block: String,
    count: usize,
    mesh: Mesh,
    /// Отдельный верхний слой с альфа-маской на резервном пути.
    masked: bool,
    /// Ранг блока — ключ порядка прозрачных слоёв ([`ground_layer_bias`]).
    rank: u32,
}

/// Ландшафт целиком, разобранный вне потока кадра.
struct BakedField {
    array: Option<Image>,
    fog_surface: Option<Mesh>,
    pits: crate::envnodes::DepositPits,
    /// Размер карты в тайлах — нужен запасному плоскому квадрату.
    w: f32,
    h: f32,
    /// Зимняя ли карта: имена блоков уже разрешены в зимние текстуры, но
    /// материалу земли нужен ещё и тон тени сезона (`colors.lib:96`).
    winter: bool,
    /// Геометрия участков. С массивом — по мешу на число слоёв клетки.
    blocks: Vec<BakedGround>,
    /// Декодированные текстуры блоков — по одной на имя блока.
    textures: Vec<(String, Image)>,
    /// Веса вкладов слоёв или исходный атлас альфа-масок резервного пути.
    mask: Option<Image>,
    /// Справочники окружения: штампы залежей, число вариантов меша у их
    /// объектов и профиль вида. Считаются здесь, потому что кадру за ними
    /// ходить нельзя — см. [`crate::envnodes::EnvWarm`].
    warm: crate::envnodes::EnvWarm,
}

/// Стадия разбора земли (живёт в [`SceneRes`]).
#[derive(Default)]
enum GroundStage {
    /// Мира ещё нет — земля не заказана.
    #[default]
    Idle,
    /// Земля считается вне потока кадра.
    Baking(Task<Box<BakedField>>),
    /// Земля залита (или её заменил плоский квадрат).
    Done,
}

/// Ландшафт целиком — тело задачи `AsyncComputeTaskPool` (кирпич N-P20).
///
/// Задача берёт с собой только поле высот, стартовый список узлов и путь к
/// папке игры: ни мира, ни хранилищ Bevy здесь нет и быть не может.
///
/// Отметки зонда остаются на своих кусках работы, но приезжают они НЕ в тот
/// кадр, который заберёт результат: `Span::drop` срабатывает в потоке задачи
/// в момент конца куска, а `perfprobe::end` дренирует счётчик КАЖДЫЙ кадр.
/// Значит доля печатается в том кадре, который в этот момент шёл, и к
/// заливке отношения не имеет.
fn bake_field(
    hf: &crate::render::water::HeightField,
    nodes: &[(u8, u16, f32, f32)],
    decor_arts: &[u16],
    rocky: &[bool],
    dir: &std::path::Path,
    winter: bool,
) -> Box<BakedField> {
    // Справочники окружения — РОВНО ОДИН счёт на матч, и он здесь. В кадре
    // их спрашивать у `importer` нельзя: он держит один мьютекс на индекс
    // файлов игры и не отпускает его на время обхода папки, а обходы в этот
    // момент идут — замер круга 1 N-P20 дал 138…339 мс на первой залежи.
    let warm = {
        let _s = crate::perfprobe::span("  земля: справочники окружения");
        crate::envnodes::warm_env(nodes, decor_arts, dir)
    };
    // Воронки залежей: под ними земля продавливается локально (см. ground_meshes).
    let pits = {
        let _s = crate::perfprobe::span("  земля: воронки");
        crate::envnodes::deposit_pits(nodes.iter().copied(), &warm.patterns, Some(dir))
    };
    // Трава C3 поклеточным атласом, песок `sandsea*` у воды и камень `rock*`
    // на непроходимых склонах — по мешу на блок текстур.
    // Базовый узор оригинала (`tile_lowground.bmp`): читается один раз на
    // матч, здесь же, вне потока кадра.
    let base = {
        let _s = crate::perfprobe::span("  земля: базовый узор");
        ground_base(dir)
    };
    let mut mask = {
        let _s = crate::perfprobe::span("  земля: атлас масок");
        ground_mask_atlas(dir)
    };
    let mut textures: Vec<(String, Image)> = Vec::new();
    let mut array = None;
    let mut dropped_blocks: Vec<String> = Vec::new();
    let ground = {
        let _s = crate::perfprobe::span("  земля: построение меша");
        let atlases = GroundAtlases {
            layouts: importer::terrain::tile_layouts(dir),
            winter,
        };
        let mut masks = mask.as_ref().and_then(masks::Masks::new);
        let mut ground =
            build_ground_meshes(hf, &pits, rocky, base.as_ref(), &atlases, masks.as_mut());
        let decode = |name: &str| {
            let _s = crate::perfprobe::span("  земля: текстуры");
            decode_ground_texture(dir, name, winter)
        };
        if let Some(masks) = masks {
            array = masks::texture_array(
                masks.blocks.len(),
                masks.blocks.iter().map(|name| decode(name)),
            );
            if array.is_some() {
                mask = masks.finish();
            } else {
                drop(ground);
                ground = build_ground_meshes(hf, &pits, rocky, base.as_ref(), &atlases, None);
            }
        }
        let mut seen = HashSet::new();
        for layer in &ground {
            if layer.count != 0 || (layer.masked && mask.is_none()) || !seen.insert(layer.block) {
                continue;
            }
            match decode(layer.block) {
                Some(image) => textures.push((layer.block.to_owned(), image)),
                None => dropped_blocks.push(layer.block.to_owned()),
            }
        }
        ground
    };
    let (cw, ch) = (hf.w.div_ceil(GROUND_CHUNK), hf.h.div_ceil(GROUND_CHUNK));
    let mut busy = Vec::new();
    let planned_layers = ground.len();
    let mut blocks = Vec::new();
    // Что и почему НЕ доехало до рендера — для свода ниже (кирпич N-C118:
    // свод печатается ПОСЛЕ решения об атласе и отбрасывания слоёв, числом
    // реально отправленного, а не намеченного).
    let mut dropped_masked = 0usize;
    for layer in ground {
        // Верхний слой без атласа масок рисовать нечем — тогда земля
        // остаётся такой, какой была до смешивания.
        if layer.masked && mask.is_none() {
            dropped_masked += 1;
            continue;
        }
        if dropped_blocks.iter().any(|b| b == layer.block) {
            continue;
        }
        busy.push(layer.chunk);
        blocks.push(BakedGround {
            block: layer.block.to_string(),
            count: layer.count,
            mesh: layer.mesh,
            masked: layer.masked,
            rank: layer.rank,
        });
    }
    // Состав земли числом: по нему видно, доехали ли песок и камень
    // (`texturemap.inc`), или карта вышла одной травой. Слои стыка считаются
    // отдельно: по ним видно, доехало ли смешивание. Куски по (блок, слой)
    // СКЛАДЫВАЮТСЯ — формат `grass1×158596` читают `ground-texture.md:94` и
    // `journal.md:2016`; сколько вышло кусков и мешей, говорит хвост.
    // Считается по `blocks` — тому, что уходит в рендер, — а отброшенное
    // названо отдельной строкой, а не молча вычтено (N-C118).
    busy.sort_unstable();
    busy.dedup();
    let mut seams = 0;
    let mut tally: Vec<(&str, bool, usize)> = Vec::new();
    for l in &blocks {
        let quads = l.mesh.count_vertices() / 4;
        seams += quads * (usize::from(l.masked) + l.count.saturating_sub(1));
        match tally
            .iter_mut()
            .find(|(b, m, _)| *b == l.block && *m == l.masked)
        {
            Some(e) => e.2 += quads,
            None => tally.push((l.block.as_str(), l.masked, quads)),
        }
    }
    info!(
        "земля: блоки {}; кусков {}×{} (занято {}), мешей {} из {}, стыков {seams}",
        tally
            .iter()
            .map(|(b, m, q)| format!("{}{}×{}", b, if *m { " (стык)" } else { "" }, q))
            .collect::<Vec<_>>()
            .join(", "),
        cw,
        ch,
        busy.len(),
        blocks.len(),
        planned_layers
    );
    if dropped_masked > 0 {
        warn!(
            "земля: не удалось загрузить атлас масок (alpha.bmp), отброшено слоёв стыка: {dropped_masked}"
        );
    }
    if !dropped_blocks.is_empty() {
        warn!(
            "земля: нет текстур блоков {} — их слои отброшены",
            dropped_blocks.join(", ")
        );
    }
    Box::new(BakedField {
        array,
        fog_surface: crate::fow::relief_mesh(hf, &pits),
        pits,
        w: hf.w as f32,
        h: hf.h as f32,
        winter,
        blocks,
        textures,
        mask,
        warm,
    })
}

/// Заливка разобранного ландшафта: всё, чего вне потока кадра сделать нельзя.
#[allow(clippy::too_many_arguments)] // слоям земли нужны оба хранилища материалов
fn install_field(
    baked: BakedField,
    commands: &mut Commands,
    scene: &mut SceneRes,
    env: &mut crate::envnodes::EnvRes,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
    materials: &mut Assets<StandardMaterial>,
    ground_materials: &mut Assets<crate::render::GroundMaterial>,
) {
    let (w, h) = (baked.w, baked.h);
    scene.fog_surface = baked.fog_surface.map(|mesh| meshes.add(mesh));
    scene.ground_pits = Some(baked.pits);
    let winter = baked.winter;
    // Справочники — окружению: до этой минуты узлы ждали кадра, теперь
    // рождаются по бюджету `SPAWN_BUDGET_MS`, ничего не спрашивая у
    // `importer` из потока кадра.
    env.take_warm(baked.warm);
    let mut any = false;
    let textures: Vec<(String, Handle<Image>)> = {
        let _s = crate::perfprobe::span("  земля: заливка текстур");
        baked
            .textures
            .into_iter()
            .map(|(b, img)| (b, images.add(img)))
            .collect()
    };
    let mask = baked.mask.map(|m| images.add(m));
    let array = baked.array.map(|a| images.add(a));
    // Все участки делят один материал массива. Для резервного пути
    // материал делится между участками с одинаковым блоком и режимом.
    let ranks = baked
        .blocks
        .iter()
        .map(|b| b.rank)
        .max()
        .map_or(0, |m| m + 1);
    let mut shared = HashMap::new();
    for b in baked.blocks {
        let texture = textures
            .iter()
            .find(|(name, _)| *name == b.block)
            .map(|(_, t)| t.clone());
        let mesh = {
            let _s = crate::perfprobe::span("  земля: заливка меша");
            meshes.add(b.mesh)
        };
        // Земля тени не отбрасывает: плоскость на y=0 может затенить
        // только себя (источник acne), а вершин у неё теперь по
        // четыре на клетку — на карте 640×640 это 1.6 млн, и гонять
        // их ещё и через теневой проход незачем.
        let ent = (
            GameEnt,
            Mesh3d(mesh),
            Transform::IDENTITY,
            bevy::light::NotShadowCaster,
        );
        let mat = shared.entry((b.block, b.masked)).or_insert_with(|| {
            ground_materials.add(crate::render::GroundMaterial {
                tile: texture,
                mask: if b.count > 0 || b.masked {
                    mask.clone()
                } else {
                    None
                },
                masked: b.masked,
                array: if b.count > 0 { array.clone() } else { None },
                shadow_tint: crate::render::shadow_tint(winter),
                bias: if b.masked {
                    ground_layer_bias(b.rank, ranks)
                } else {
                    0.0
                },
            })
        });
        commands.spawn((ent, MeshMaterial3d(mat.clone())));
        any = true;
    }
    if !any {
        spawn_flat_ground(commands, scene, meshes, materials, w, h);
    }
}

/// Запасная земля: прежний плоский цвет на одном квадрате во всю карту —
/// когда папки игры нет или ни одна текстура блока не прочиталась.
fn spawn_flat_ground(
    commands: &mut Commands,
    scene: &mut SceneRes,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    w: f32,
    h: f32,
) {
    let mat = material(scene, materials, MatKey::Ground);
    commands.spawn((
        GameEnt,
        Mesh3d(meshes.add(Plane3d::default().mesh().size(w, h))),
        MeshMaterial3d(mat),
        Transform::from_xyz(w / 2.0, 0.0, h / 2.0),
    ));
}

/// Земля, препятствия и свет — при первом появлении мира (карта приезжает
/// со снапшотом и в течение матча не меняется, лечение её не трогает).
///
/// Тяжёлая половина — воронки залежей, меш земли и декод его диффузок —
/// считается ВНЕ ПОТОКА КАДРА (кирпич N-P20). Замер стартового кадра партии
/// до правки (`perf-plan.md` §10.4): кадр 296.7 мс, из них ландшафт 282.1
/// (построение меша 144.4, воронки 128.8, текстуры 7.4) — последний спайк
/// партии. В кадре осталось только то, чего вне его сделать нельзя:
/// `Assets::add` и спавн сущности ([`install_field`]).
///
/// Луч ввода, миникарта и вода используют то же поле высот даже до
/// завершения сборки меша. Визуальные чаши залежей не меняют это поле.
#[allow(clippy::too_many_arguments)] // земле нужны все хранилища ассетов
pub fn setup_field(
    mut commands: Commands,
    mut game: ResMut<Game>,
    net: Res<NetRes>,
    game_dir: Res<GameDirRes>,
    mut scene_res: ResMut<SceneRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut ground_materials: ResMut<Assets<crate::render::GroundMaterial>>,
    mut water_materials: ResMut<Assets<crate::render::water::WaterMaterial>>,
    mut minimap: ResMut<crate::minimap::MinimapRes>,
    mut env: ResMut<crate::envnodes::EnvRes>,
    mut relief: ResMut<ReliefRes>,
) {
    let scene = &mut *scene_res;

    // 0. Забрать землю, если разбор вне кадра закончился. Опрос РОВНО ОДИН:
    //    `poll_once` ЗАБИРАЕТ результат задачи, и второй опрос вернёт `None`.
    let baked = match &mut scene.ground {
        GroundStage::Baking(task) => block_on(poll_once(&mut *task)),
        _ => None,
    };
    if let Some(baked) = baked {
        scene.ground = GroundStage::Done;
        install_field(
            *baked,
            &mut commands,
            scene,
            &mut env,
            &mut meshes,
            &mut images,
            &mut materials,
            &mut ground_materials,
        );
    }

    if scene.ground_spawned {
        return;
    }
    let Some(world) = net.world() else {
        return;
    };
    let (w, h) = (world.map.width() as f32, world.map.height() as f32);
    // Сезон карты (`GetSeasonType`): его читает вся клиентская половина зимы —
    // тайлы земли здесь, диффузки объектов в `envnodes`/`buildings`, тон тени
    // в материалах ([`client::logic::season`], кирпич N-C43).
    let winter = world.map_options().winter();

    // Поле высот карты (у сценарных карт нулевое) — по нему садятся вершины
    // земли, выбирается песок у воды и строится текстура высот для воды. За
    // `Arc`, потому что та же копия уезжает в задачу разбора земли.
    let _sp = crate::perfprobe::span("  земля: поле высот");
    let hf = Arc::new(crate::render::water::HeightField::from_map(&world.map));
    // Та же копия — всем, кто садит объекты на землю ([`ReliefRes`]).
    relief.0 = Some(hf.clone());
    // Крайние высоты рельефа — вход и границы каскадов, и круга теневых
    // caster'ов: считать их по нулю нельзя, земля не плоская (N-P16).
    scene.relief = hf.range();
    let terrain = crate::camera::Terrain::new(hf.clone(), scene.relief);
    // Первая копия мира уже пришла в pump до создания поля.
    terrain.raise_boxes(&mut game.units);
    terrain.raise_building_pick_boxes(&mut game.buildings);
    game.terrain = terrain;
    drop(_sp);

    // Стартовый список узлов окружения: он уходит и в миникарту, и в разбор
    // воронок залежей. СТАРТОВЫЙ — срубленный позже лес с миникарты
    // оригинала не пропадает (`minimap.md` §4 п. 2).
    let nodes: Vec<(u8, u16, f32, f32)> = world
        .nodes
        .iter()
        .filter(|n| n.alive)
        .map(|n| {
            (
                n.kind,
                n.art,
                n.pos.x.to_num::<f32>(),
                n.pos.y.to_num::<f32>(),
            )
        })
        .collect();
    // Непроходимые склоны — маска клеток для текстуры камня
    // ([`crate::render::water::rock_tile`]). Тег рельефа лежит в ПОЛУКЛЕТКАХ,
    // а текстура кладётся на клетку, поэтому клетка считается склоном, если
    // им оказалась хоть одна её четверть: это и есть
    // `GetMapCollisionTagInRadius(x, y, 0)` оригинала.
    let rocky: Vec<bool> = {
        let (mw, mh) = (world.map.width() as i32, world.map.height() as i32);
        let mut v = vec![false; (mw * mh) as usize];
        for ty in 0..mh {
            for tx in 0..mw {
                v[(ty * mw + tx) as usize] =
                    [(0, 0), (1, 0), (0, 1), (1, 1)]
                        .into_iter()
                        .any(|(dx, dy)| {
                            world
                                .map
                                .tag(tx * 2 + dx, ty * 2 + dy, sim::map::Layer::Units)
                                == sim::map::TAG_TERRAIN
                        });
            }
        }
        v
    };
    // Породы декора — тем же списком в задачу: профиль `.prop` у травы
    // спрашивается один раз на матч, а не из кадра (`EnvWarm`). Пород
    // десятки, объектов тысячи, поэтому в задачу едут только РАЗНЫЕ.
    let decor_arts: Vec<u16> = {
        let mut v: Vec<u16> = world.decor.iter().map(|d| d.art).collect();
        v.sort_unstable();
        v.dedup();
        v
    };

    let _sp = crate::perfprobe::span("  земля: миникарта");
    // Подложка миникарты запекается по тому же полю высот и ровно один раз на
    // карту — как `GUIMiniMapUpdate` оригинала (`minimap.md` §4 п. 1).
    minimap.bake_terrain(
        &hf,
        &world.map,
        nodes.iter().map(|(k, _, x, y)| (*k, *x, *y)),
    );
    drop(_sp);
    let _sp = crate::perfprobe::span("  земля: статистика");
    // Одна строка на матч: по ней видно, что за карта приехала со снапшотом
    // (плоская сценарная или с рельефом и водой) — без неё «воды не видно»
    // не отличить от «воды в карте нет».
    {
        let (mw, mh) = (world.map.width() as i32, world.map.height() as i32);
        let (fw, fh) = world.map.water_field_dims();
        let mut deepest = (0.0f32, 0, 0);
        let mut highest = (0.0f32, 0, 0);
        let (mut below_plane, mut sand, mut rock) = (0u32, 0u32, 0u32);
        for y in 0..mh {
            for x in 0..mw {
                let h = hf.vertex(x, y);
                if h < deepest.0 {
                    deepest = (h, x, y);
                }
                if h > highest.0 {
                    highest = (h, x, y);
                }
                if h < -0.5 {
                    below_plane += 1;
                }
                if crate::render::water::shore_tile(&hf, x, y) != crate::render::water::TILE_GRASS {
                    sand += 1;
                } else if rocky[(y * mw + x) as usize]
                    && crate::render::water::rock_tile(&hf, x, y).is_some()
                {
                    rock += 1;
                }
            }
        }
        let tiles = (mw * mh) as f32;
        // Горные меши в декоре: «гор на карте нет» отличается от «горы не
        // нарисовались» только этим числом, а искать их глазами по карте
        // 320×320 дорого.
        let mounts = world
            .decor
            .iter()
            .filter(|d| {
                data::patterns::art_prop(d.art).is_some_and(|s| s.starts_with("terrainmesh"))
            })
            .count();
        info!(
            "террейн: {mw}×{mh} тайлов, водных полей {} (сетка {fw}×{fh}, из штампов {}), песка {sand} ({:.1} %), \
             камня {rock} ({:.1} %), гор {mounts}, \
             ниже уровня глади -0.5 {below_plane} ({:.1} %), глубже всего {:.2} в ({}, {}), \
             выше всего {:.2} в ({}, {})",
            world.map.water_field_count(),
            world.map.stamp_water_fields().len(),
            sand as f32 * 100.0 / tiles,
            rock as f32 * 100.0 / tiles,
            below_plane as f32 * 100.0 / tiles,
            deepest.0,
            deepest.1,
            deepest.2,
            highest.0,
            highest.1,
            highest.2,
        );
    }
    drop(_sp);

    // Заказ земли — вне потока кадра. Нет папки игры: текстуры брать неоткуда,
    // и ждать нечего — сразу прежний плоский квадрат во всю карту.
    match game_dir.0.clone() {
        Some(dir) => {
            let hf_job = hf.clone();
            scene.ground = GroundStage::Baking(AsyncComputeTaskPool::get().spawn(async move {
                bake_field(&hf_job, &nodes, &decor_arts, &rocky, &dir, winter)
            }));
        }
        None => {
            scene.ground = GroundStage::Done;
            // Считать справочники неоткуда — окружение сразу идёт запасным
            // путём (воронка без штампа, вариант меша один), как и до кирпича.
            env.take_warm(crate::envnodes::EnvWarm::default());
            scene.fog_surface =
                crate::fow::relief_mesh(&hf, &default()).map(|mesh| meshes.add(mesh));
            spawn_flat_ground(&mut commands, scene, &mut meshes, &mut materials, w, h);
        }
    }

    // Гладь воды: регулярная сетка и отдельные поля 2×2 из штампов.
    let _sp = crate::perfprobe::span("  земля: вода");
    crate::render::water::spawn_water(
        &mut commands,
        &world.map,
        &hf,
        game_dir.0.as_deref(),
        winter,
        &mut images,
        &mut meshes,
        &mut water_materials,
    );

    drop(_sp);

    // Серые кубы — отладочный вид препятствий ГОЛЫХ сценарных карт (battle,
    // formation, archer, sandbox): там у препятствия нет своей модели, и без
    // куба его вообще не видно. На карте с настоящим рельефом непроходимы
    // вода и склоны, и у них своя геометрия: куб на каждый мокрый тайл залил
    // бы всю реку серым — отсюда прежнее условие `hf.is_flat()`.
    //
    // Но карта ПАРТИИ бывает сухой и плоской («Суша»), и условие её
    // пропускало: под каждым деревом, камнем, залежью и зданием вырастал
    // серый куб. Замер N-P18 (2026-08-26): 7.9 с в стартовом кадре — вся его
    // ландшафтная часть, — плюс десятки тысяч сущностей, которые Bevy потом
    // гоняет каждый кадр. Признак карты партии — узлы окружения: их кладёт
    // только `Scenario::Match` (`server/lib.rs:462`), у сценариев список пуст.
    if world.nodes.is_empty() && hf.is_flat() {
        let _sp = crate::perfprobe::span("  земля: кубы препятствий");
        let block_mat = material(scene, &mut materials, MatKey::Block);
        let block_mesh = meshes.add(Cuboid::new(1.0, 0.6, 1.0));
        let mut cubes = 0u32;
        for ty in 0..world.map.height() as i32 {
            for tx in 0..world.map.width() as i32 {
                if world.map.is_blocked(tx, ty) {
                    cubes += 1;
                    commands.spawn((
                        GameEnt,
                        Mesh3d(block_mesh.clone()),
                        MeshMaterial3d(block_mat.clone()),
                        Transform::from_xyz(tx as f32 + 0.5, 0.3, ty as f32 + 0.5),
                    ));
                }
            }
        }
        info!("сцена: отладочных кубов препятствий {cubes} (голая сценарная карта)");
    }

    // Солнце террейна — то же направление, что фикс-солнце VAT-шейдера
    // (цвет моделей толпы задаёт их собственный ламберт, но в shadow map
    // солнца они рисуются честными caster'ами — см. render/vat_prepass.wgsl).
    // Карта теней ОДНА, как у оригинала (`ShadowIndex = 0`, `light.ref:52`;
    // одна `gl_TextureMatrix[3]` на все классы, одна пара полей `+0xb4/+0xb8`
    // объекта карты — `docs/spec/shadow-9tap.md` §5). Каскадов было два, и с
    // девятью тапами оригинала это стало ошибкой, а не оптимизацией: шаг тапа
    // задан в ТЕКСЕЛЯХ карты (`1/shadowSize` у объектов, `1/512` у земли), и
    // при двух каскадах разного мирового масштаба один и тот же шаг даёт по
    // разные стороны границы РАЗНУЮ ширину полутени — скачок мягкости поперёк
    // экрана, которого в оригинале нет ни при каком разрешении.
    // Обе границы объёма — края ВИДИМОЙ земли ([`shadow_volume`]), и здесь
    // они выставлены по потолку зума лишь на первый кадр: дальше их каждый
    // кадр ведёт [`sync_shadow_volume`] по текущей высоте камеры. Сторона
    // карты — 2048, как в профиле оригинала (`config.res:374`), решение
    // владельца 2026-09-05.
    //
    commands.spawn((
        GameEnt,
        DirectionalLight {
            illuminance: SUN_ILLUMINANCE,
            shadow_maps_enabled: crate::perfprobe::shadow_map_size() > 0,
            // Меньше нормального сдвига (умолчание Bevy 1.8 текселя) — иначе
            // выборку уводит по нормали и тонкие детали силуэта (ноги, пика)
            // съедаются в «бесформенное пятно» (спека `docs/spec/shadows.md`
            // §5, §6.2). Глубинный сдвиг оставляем штатным против acne.
            shadow_normal_bias: 0.7,
            ..default()
        },
        {
            let (near, far) = shadow_volume(crate::camera::HEIGHT_MAX, scene.relief);
            CascadeShadowConfigBuilder {
                num_cascades: SUN_CASCADES,
                minimum_distance: near,
                maximum_distance: far,
                ..default()
            }
            .build()
        },
        Transform::from_translation(SUN_DIR * 60.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    scene.ground_spawned = true;
}

/// Инстанс-строка юнита: цикл/фаза от аниматора, четвёртое поле — ЦВЕТ
/// владельца (`gMap.players[owner].color`), а не индекс стороны: шейдер берёт
/// по нему `gKeyColor` (`docs/spec/player-color.md` §10.1 п. 2).
fn unit_instance(
    game: &Game,
    slot_idx: usize,
    class: u16,
    owner: u8,
) -> crate::render::VatInstance {
    let row = vat_instance(game.anim.pose(slot_idx, class), game.color_of(owner) as f32);
    // Для отдельного ID-кадра храним общий для всех частей номер слота
    // мира. В штатном шейдере четвёртая компонента прошлой позы не читается.
    #[cfg(all(test, feature = "frame-series"))]
    let row = {
        let mut tagged = row;
        tagged[1][3] = (slot_idx + 1) as f32;
        tagged
    };
    row
}

pub(crate) fn vat_instance(
    pose: Option<client::logic::anim::Pose>,
    color: f32,
) -> crate::render::VatInstance {
    let Some(pose) = pose else {
        return [[0.0, 1.0, 0.0, color], [0.0; 4]];
    };
    let s = pose.current;
    let old = pose
        .previous
        .map_or([0.0; 4], |(a, b, w)| [a as f32, b as f32, w, 0.0]);
    [[s.start as f32, s.len as f32, s.phase, color], old]
}

// У 20 тысяч корней с дочерними мешами один только CPU-спавн занимает
// десятки мс. Под заставкой выдаём их порциями.
pub(crate) const UNIT_BATCH: usize = 4096;
// Прогрев ACL в N-C64 занимал ещё 175 мс после готовности земли.
// Затянувшийся бейк не должен навсегда заблокировать вход в партию.
const MODEL_GRACE: std::time::Duration = std::time::Duration::from_millis(500);

/// Ввод обрабатывается ПЕРЕД pump. Начинать выдачу приказов можно на
/// первом кадре после снятия заставки (она также ждёт землю и окружение).
/// Bevy проверяет вложенный run_if и в меню, до создания SceneRes.
/// Сеть, пауза и меню не ждут.
pub fn unit_input_ready(
    scene: Option<Res<SceneRes>>,
    loading: Res<crate::loading::LoadingRes>,
) -> bool {
    !loading.shown && scene.is_some_and(|s| s.units_ready())
}

/// Юниты по снимку интерполятора: позиция — lerp(prev, curr, alpha),
/// поворот — сглаженный facing (root ставит агент A, мы только дети).
/// В Loading рисуется стоп-кадр (interp держит последний снимок).
#[allow(clippy::too_many_arguments)] // рендер-системе нужны все эти ресурсы
pub fn sync_units(
    mut commands: Commands,
    loading: Option<Res<crate::loading::LoadingRes>>,
    game: Res<Game>,
    sel: Res<SelRes>,
    fow: Res<FowRes>,
    settings: Res<BrushSettings>,
    relief: Res<ReliefRes>,
    mut scene_res: ResMut<SceneRes>,
    mut vat_res: ResMut<VatRes>,
    mut brush_res: ResMut<BrushRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut roots: Query<&mut Transform, With<UnitRoot>>,
    mut vis: Query<&mut Visibility>,
    mut mats: Query<&mut MeshMaterial3d<StandardMaterial>>,
) {
    let scene = &mut *scene_res;
    let vat = &mut *vat_res;
    let brushes = &mut *brush_res;
    let n = game.interp.curr.len();
    let loading = loading.filter(|l| l.shown);
    scene.deferred_units = n == 0 && loading.as_ref().is_some_and(|l| l.wait_for_army());
    let startup_age = (n > UNIT_BATCH && loading.is_some()).then(|| {
        scene
            .first_batch
            .get_or_insert_with(std::time::Instant::now)
            .elapsed()
    });
    // При непрерывной смене снимков не оставляем вечную заставку даже
    // если каждый кадр приходит больше новых юнитов, чем бюджет создания.
    let starting = startup_age.is_some_and(|age| age < std::time::Duration::from_secs(2));
    let wait_pending = startup_age.is_some_and(|age| age < MODEL_GRACE);
    let mut budget = UNIT_BATCH;
    if scene.ents.len() < n {
        scene.ents.resize_with(n, || None);
    }
    scene.ramps.retain(|id, _| {
        game.interp
            .curr
            .get(id.index as usize)
            .is_some_and(|u| u.alive && u.id == *id)
    });
    let highlighted: HashSet<_> = sel.highlighted_units().collect();

    for i in 0..scene.ents.len() {
        let alive_pos = if i < n {
            game.interp.pos(i, game.alpha)
        } else {
            None
        };
        // Слот может сменить поколение между снимками без кадра «мёртв».
        if alive_pos.is_none()
            || scene.ents[i].is_some_and(|e| e.generation != game.interp.curr[i].id.generation)
        {
            if let Some(e) = scene.ents[i].take() {
                if let Body::Vat { class, slot } = e.body {
                    if let Some(parts) = vat.parts_mut(class) {
                        parts.release(slot);
                    }
                }
                commands.entity(e.root).despawn();
            }
        }
        let Some((x, y)) = alive_pos else {
            continue;
        };
        let v = game.interp.curr[i];
        if let Some(UnitEnt {
            root,
            body: Body::Disk { .. },
            ..
        }) = scene.ents[i]
        {
            // Пока нет бюджета на замену, оставляем видимый диск и обновляем
            // его как обычно. Иначе старый и новый корни сменятся за один flush.
            if budget > 0
                && matches!(
                    vat.classes.get(v.class as usize),
                    Some(ClassVisual::Ready(_))
                )
            {
                commands.entity(root).despawn();
                scene.ents[i] = None;
                if !starting {
                    budget -= 1;
                }
            }
        }
        if starting && scene.ents[i].is_none() {
            // Ждём только нужные живым юнитам классы. Failed и отсутствие
            // записи сразу получают диски. Во время игры новые юниты не ждут.
            if budget == 0
                || (wait_pending
                    && matches!(
                        vat.classes.get(v.class as usize),
                        Some(ClassVisual::Pending)
                    ))
            {
                scene.deferred_units = true;
                continue;
            }
            budget -= 1;
        }
        // Юнит сидит НА земле: `AutoOffset = True` + `ocoTerrain`
        // (`ref/refunit.prop:290-291`), движок пересаживает его лучом вниз
        // каждый шаг. Наклона по склону нет — только подъём ([`ReliefRes`]).
        let height = v.naval.surface().unwrap_or_else(|| relief.y(x, y));
        let pos = Vec3::new(x, height, y);
        let mut rot = Quat::from_rotation_y(game.interp.facing.get(i).copied().unwrap_or(0.0));
        let time = game.world_time.as_secs_f32();
        let closing = if v.naval.is_water() {
            rot *= vat.rocking(v.class, time);
            ships::closing(&mut scene.ramps, v, time)
        } else {
            None
        };
        let want_ring = highlighted.contains(&v.id);
        // Туман юнита НЕ ПРЯЧЕТ: у оригинала объект под пеленой рисуется и
        // тень отбрасывает всегда (FOW — не слагаемое шейдера объекта, а
        // ПОВЕРХНОСТЬ поверх сцены: `SetFOWElevation`,
        // `docs/spec/fog-of-war.md` §6.2, §8), поэтому чужой солдат у кромки
        // обзора не мигает, а гаснет вместе с землёй под ним. Гасит пелена на
        // материале ([`crate::render::VatMaterial`]), и под сплошной чернотой
        // от него не остаётся ни пикселя.
        //
        // Исключение — аварийный ДИСК класса без модели: он ходит обычным
        // `StandardMaterial`, пелены на нём нет, и его по-прежнему прячет
        // выключатель (в кадр он попадает только без копии игры).
        //
        // Кисть под ногами гасить не нужно вовсе: она лежит на земле
        // (`Y_RING` 0.02), а полотно пелены — на `Y_FOG` 0.06 ПОВЕРХ неё, и
        // чернит её тем же блендом, что и землю. Ровно так работает
        // `SetFOWElevation` оригинала: всё, что ниже пелены, ею и перекрыто.
        let want_shown = matches!(
            scene.ents[i],
            Some(UnitEnt {
                body: Body::Vat { .. },
                ..
            })
        ) || fow.shows(v.owner, x, y);

        match scene.ents[i] {
            Some(ent) => {
                if let Ok(mut tf) = roots.get_mut(ent.root) {
                    // Смена позы VAT не двигает корень. Стоящему юниту
                    // не нужна повторная передача трансформа детям.
                    if tf.translation != pos || tf.rotation != rot {
                        tf.translation = pos;
                        tf.rotation = rot;
                    }
                }
                if ent.shown != want_shown {
                    if let Ok(mut vv) = vis.get_mut(ent.root) {
                        *vv = if want_shown {
                            Visibility::Inherited
                        } else {
                            Visibility::Hidden
                        };
                    }
                    if let Some(e) = scene.ents[i].as_mut() {
                        e.shown = want_shown;
                    }
                }
                match ent.body {
                    Body::Vat { class, slot } => {
                        if let Some(parts) = vat.parts_mut(class) {
                            let row = unit_instance(&game, i, class, v.owner);
                            if v.naval.is_water() {
                                parts.write_ship(slot, row, v, time, closing);
                            } else {
                                parts.write(slot, row);
                            }
                        }
                        // Инструмент в руке: аниматор говорит НОМЕР варианта
                        // (`_unit_ManagePeasantAttach`), сущность одна и та же
                        // — меняем ей меш с материалом.
                        if let Some(tool) = ent.tool {
                            // Ключ — ИМЯ сыгранного цикла, как в оригинале:
                            // `_unit_ManagePeasantAttach(hnd, anim)` получает
                            // уже выбранную строку (`u/ontagstates.inc:533-534`),
                            // поэтому мешок/бревно/тачка не могут разойтись с
                            // телом, которое их несёт.
                            let want = game.anim.tool(i, class);
                            if want != ent.tool_shown {
                                apply_tool(&mut commands, vat, class, tool, want);
                                if let Some(e) = scene.ents[i].as_mut() {
                                    e.tool_shown = want;
                                }
                            }
                        }
                    }
                    Body::Disk { disk, mat } => {
                        let kind = kind_of(&game.class_sids, v.class, v.ranged);
                        let key = MatKey::Unit {
                            owner: v.owner,
                            kind,
                        };
                        if mat != key {
                            let h = material(scene, &mut materials, key);
                            if let Ok(mut m) = mats.get_mut(disk) {
                                m.0 = h;
                            }
                            if let Some(e) = scene.ents[i].as_mut() {
                                e.body = Body::Disk { disk, mat: key };
                            }
                        }
                    }
                }
                let brush = unit_brush(&game, *settings, v.owner, want_ring, v.birth);
                if ent.ring_brush != brush {
                    if let Some(ring) = ent.ring {
                        if let Some(h) = brush.and_then(|b| brushes.brush(b)) {
                            if let Ok(mut m) = mats.get_mut(ring) {
                                m.0 = h;
                            }
                        }
                        // Погашенная кисть остаётся сущностью: включить её
                        // обратно дешевле, чем пересоздавать.
                        if let Ok(mut vv) = vis.get_mut(ring) {
                            *vv = if brush.is_some() {
                                Visibility::Inherited
                            } else {
                                Visibility::Hidden
                            };
                        }
                    }
                    if let Some(e) = scene.ents[i].as_mut() {
                        e.ring_brush = brush;
                    }
                }
            }
            None => {
                // Кисть юнита: сторона квадрата ОДНА И ТА ЖЕ у любого класса
                // (`size := 0.7`, `init.script:111` — спека §7 п. 7), меняется
                // только материал. В воротах birth гасит видимость, но уже
                // видимый юнит сохраняет корень и детей после выхода.
                // Поэтому материал берём независимо от видимости кисти
                // (gui.script:3399–3402), как и при выключенной подсветке.
                let ctx = unit_ctx(&game, v.owner, want_ring, v.birth);
                let brush = settings.brush(ctx);
                let ring_brush = brushes
                    .brush(brushes::material_of(ctx))
                    .map(|m| (brushes.quad(&mut meshes, UNIT_BRUSH_TILES), m));
                let flat = Quat::from_rotation_x(-FRAC_PI_2);
                let root = commands
                    .spawn((
                        UnitRoot,
                        GameEnt,
                        Transform::from_translation(pos).with_rotation(rot),
                        Visibility::Inherited,
                    ))
                    .id();
                let mut tool = None;
                let body = match vat.parts_mut(v.class) {
                    Some(parts) => {
                        let slot = parts.alloc();
                        let row = unit_instance(&game, i, v.class, v.owner);
                        if v.naval.is_water() {
                            parts.write_ship(slot, row, v, time, closing);
                        } else {
                            parts.write(slot, row);
                        }
                        // По одной меш-сущности на ПОСТОЯННУЮ часть (всадник +
                        // конь и т.п.), все с общим слотом. У колёс свой
                        // локальный трансформ, остальные уже в осях родителя.
                        for b in parts.fixed() {
                            let ent = commands
                                .spawn((
                                    Mesh3d(b.mesh.clone()),
                                    MeshMaterial3d(b.material.clone()),
                                    MeshTag(slot),
                                    Transform::IDENTITY,
                                    b.aabb,
                                ))
                                .id();
                            if let Some(mount) = b.wheel {
                                commands.entity(ent).insert(mount.attach(pos, rot));
                            }
                            commands.entity(root).add_child(ent);
                        }
                        // Сменные части (инструмент крестьянина) — ОДНА
                        // сущность, изначально скрытая: слоты в их батчах уже
                        // заняты лок-степом, меш выберет аниматор.
                        if parts.has_variants() {
                            let first = &parts.parts[0];
                            let ent = commands
                                .spawn((
                                    Mesh3d(first.mesh.clone()),
                                    MeshMaterial3d(first.material.clone()),
                                    MeshTag(slot),
                                    Transform::IDENTITY,
                                    first.aabb,
                                    Visibility::Hidden,
                                ))
                                .id();
                            commands.entity(root).add_child(ent);
                            tool = Some(ent);
                        }
                        Body::Vat {
                            class: v.class,
                            slot,
                        }
                    }
                    None => {
                        let kind = kind_of(&game.class_sids, v.class, v.ranged);
                        let key = MatKey::Unit {
                            owner: v.owner,
                            kind,
                        };
                        let disk_h = disk_mesh(scene, &mut meshes, v.class, v.radius);
                        let unit_mat = material(scene, &mut materials, key);
                        let disk = commands
                            .spawn((
                                Mesh3d(disk_h),
                                MeshMaterial3d(unit_mat),
                                Transform::from_xyz(0.0, Y_DISK, 0.0).with_rotation(flat),
                            ))
                            .id();
                        // «Нос» направления — только у диска-фолбэка: модель
                        // показывает перёд сама, а тёмный квад у ног читался
                        // на стенде как обрубленная «тень квадратиком».
                        let nose = commands
                            .spawn((
                                Mesh3d(nose_mesh(scene, &mut meshes)),
                                MeshMaterial3d(material(scene, &mut materials, MatKey::Nose)),
                                Transform::from_xyz(0.0, Y_NOSE, -v.radius * DISK_R_FACTOR * 0.75)
                                    .with_rotation(flat),
                            ))
                            .id();
                        commands.entity(root).add_children(&[disk, nose]);
                        // Диск пелены не знает — прячем корень по-старому.
                        if !want_shown {
                            commands.entity(root).insert(Visibility::Hidden);
                        }
                        Body::Disk { disk, mat: key }
                    }
                };
                // Кисть есть под КАЖДЫМ юнитом (видимость наследуется от root,
                // то есть уходит вместе с юнитом в туман); роль задаёт материал.
                // Без копии игры текстур кистей нет — тогда кисти нет вовсе.
                let ring = ring_brush.map(|(mesh, mat)| {
                    let e = commands
                        .spawn((
                            Mesh3d(mesh),
                            MeshMaterial3d(mat),
                            NotShadowCaster,
                            Transform::from_xyz(0.0, Y_RING, 0.0).with_rotation(flat),
                            if brush.is_some() {
                                Visibility::Inherited
                            } else {
                                Visibility::Hidden
                            },
                        ))
                        .id();
                    commands.entity(root).add_child(e);
                    e
                });
                scene.ents[i] = Some(UnitEnt {
                    root,
                    generation: v.id.generation,
                    ring,
                    ring_brush: brush,
                    body,
                    shown: matches!(body, Body::Vat { .. }) || want_shown,
                    tool,
                    tool_shown: None,
                    casts: true,
                });
            }
        }
    }
}

/// Отсечение теневых caster'ов юнитов по видимой земле (кирпич N-P16).
///
/// Юнит за кругом видимой земли положить тень В КАДР не может — гнать его
/// через теневой проход незачем. Круг считает [`crate::camera::visible_ground_disc`]
/// по высоте камеры, формату окна И РЕЛЬЕФУ карты: чем ниже земля, тем дальше
/// уходит её видимый край (дно оврага −2.964, дно воды до −4.95), и расчёт по
/// плоскости срезал бы тени над оврагом у верхней кромки кадра.
///
/// Запас круга — ДЛИНА ТЕНИ КЛАССА, а не константа: `(высота AABB − низ
/// рельефа) · 1.4966`. Ноги юнита у нас всегда на `y = 0` (`sync_units` ставит
/// `Vec3::new(x, 0.0, y)`), а тень ложится на землю, которая может лежать на
/// −4.95, поэтому вычитается низ рельефа. У пикинёра выходит **3.6** тайла на
/// сухой карте, у фрегата — **10.7** сухо и **18.1** над водой
/// (`model-scale.md:393-402`). Прежняя константа 8 тень корабля резала.
///
/// Это НЕ «убрали тени вдали», а точное отсечение: число caster'ов в shadow
/// map меняется, силуэты — нет.
///
/// Кэш длины ключуется ТОЛЬКО классом, то есть молча полагается на то, что
/// низ рельефа за партию не меняется. Сегодня это так: `SceneRes::relief`
/// ставится один раз при разборе земли. Видимое снятие тени
/// у дальних солдат данными оригинала не подтверждается — единственная
/// дистанция, привязанная там к мешу, `DistanceMax = 150`
/// (`actors/ref/refobj.actor:95`), накрывает весь экран целиком
/// (`camera::visible_corner_distance` при высоте 58 = 131.3 тайла на 16:9).
#[allow(clippy::too_many_arguments)] // геометрия кадра, реестр классов и зонд
pub fn sync_unit_shadows(
    mut commands: Commands,
    game: Res<Game>,
    rig: Res<crate::camera::CamRig>,
    vat: Res<VatRes>,
    windows: Query<&Window>,
    children: Query<&Children>,
    mut scene_res: ResMut<SceneRes>,
    mut probe: ResMut<crate::perfprobe::FrameProbe>,
) {
    let aspect = windows
        .iter()
        .next()
        .map(|w| w.width() / w.height().max(1.0))
        .unwrap_or(16.0 / 9.0);
    let scene = &mut *scene_res;
    let relief = scene.relief;
    let (dy, radius) = crate::camera::visible_ground_disc(rig.height, aspect, relief);
    let center = Vec2::new(rig.focus.x, rig.focus.y + dy);
    // Счётчик N-P16: сколько юнитов уходит в теневой проход, а сколько нет.
    let probing = probe.on();
    for i in 0..scene.ents.len() {
        let Some(ent) = scene.ents[i] else {
            continue;
        };
        let Some((x, y)) = game.interp.pos(i, game.alpha) else {
            continue;
        };
        let keep = radius + shadow_reach(scene, &vat, relief.0, ent.body);
        let (on2, off2) = (keep * keep, (keep + SHADOW_CASTER_HYST).powi(2));
        let d2 = Vec2::new(x, y).distance_squared(center);
        let want = if ent.casts { d2 <= off2 } else { d2 <= on2 };
        if probing {
            probe.units += 1;
            probe.unit_casters += u32::from(want);
        }
        if want == ent.casts {
            continue;
        }
        let Ok(kids) = children.get(ent.root) else {
            continue;
        };
        for c in kids.iter() {
            // Кисть под ногами не отбрасывает тени НИКОГДА — её флаг не наш.
            if Some(c) == ent.ring {
                continue;
            }
            if want {
                commands.entity(c).remove::<NotShadowCaster>();
            } else {
                commands.entity(c).insert(NotShadowCaster);
            }
        }
        if let Some(e) = scene.ents[i].as_mut() {
            e.casts = want;
        }
    }
}

/// Теневой объём — по ТЕКУЩЕЙ высоте камеры, каждый кадр.
///
/// Считался он однажды, при спавне солнца, и от потолка зума `HEIGHT_MAX` —
/// то есть на любом приближении карта теней продолжала накрывать всю землю
/// дальнего плана, которой в кадре уже нет. Цена промаха мерится прямо:
/// мировой размер тексела равен диаметру ортобокса, делённому на сторону
/// карты, а ширина полутени земли — `диаметр/256` тайла (девять тапов с шагом
/// `1/512` в UV, `ground.wgsl`). На высоте 38 диаметр падает со 147 тайлов до
/// 49, то есть полутень с 0.57 тайла до 0.19 — втрое.
///
/// Дрожание лечится тем же: покрытие квантовано на девять тапов по сетке
/// текселей, и чем крупнее тексель, тем сильнее тень СКАЧЕТ вслед за
/// анимацией покоя вместо того, чтобы плыть (разбор N-C75 §3).
pub fn sync_shadow_volume(
    rig: Res<crate::camera::CamRig>,
    scene: Res<SceneRes>,
    mut sun: Query<&mut CascadeShadowConfig, With<DirectionalLight>>,
) {
    let (near, far) = shadow_volume(rig.height, scene.relief);
    for mut cfg in &mut sun {
        // Через `Mut` без сравнения не пишем: смена конфигурации помечает
        // солнце изменённым и заставляет Bevy пересобирать каскады, а на
        // неподвижной камере пересобирать нечего.
        let same = (cfg.minimum_distance - near).abs() < 1e-3
            && cfg.bounds.last().is_some_and(|b| (b - far).abs() < 1e-3);
        if same {
            continue;
        }
        cfg.minimum_distance = near;
        if let Some(b) = cfg.bounds.last_mut() {
            *b = far;
        }
    }
}

/// Насколько далеко от юнита может лечь его тень, тайлы. Кэшируется по классу:
/// AABB класса за жизнь партии не меняется, а спрашивать его на каждый юнит
/// каждый кадр — лишняя работа. Диск-фолбэк высоты не имеет.
fn shadow_reach(scene: &mut SceneRes, vat: &VatRes, low: f32, body: Body) -> f32 {
    let Body::Vat { class, .. } = body else {
        return (0.0 - low) * SHADOW_PER_HEIGHT + SHADOW_CASTER_SLACK;
    };
    let idx = class as usize;
    if scene.shadow_reach.len() <= idx {
        scene.shadow_reach.resize(idx + 1, 0.0);
    }
    if scene.shadow_reach[idx] == 0.0 {
        // Класс ещё не разобран (юнит рисуется диском) — НЕ кэшируем: иначе
        // высота 0 осталась бы у класса навсегда и обрезала бы тень.
        let Some(tall) = vat.class_height(class) else {
            return (0.0 - low) * SHADOW_PER_HEIGHT + SHADOW_CASTER_SLACK;
        };
        scene.shadow_reach[idx] = (tall - low) * SHADOW_PER_HEIGHT + SHADOW_CASTER_SLACK;
    }
    scene.shadow_reach[idx]
}

/// Подмена сменной части: `want` — номер варианта инструмента (None — скрыть).
/// Слот инстанс-буфера у всех частей класса общий и уже занят, поэтому меняются
/// только меш, материал и AABB; `MeshTag` остаётся прежним.
fn apply_tool(
    commands: &mut Commands,
    vat: &mut VatRes,
    class: u16,
    tool: Entity,
    want: Option<u32>,
) {
    let Some(parts) = vat.parts_mut(class) else {
        return;
    };
    match want.and_then(|k| parts.variant(k)) {
        Some(b) => {
            commands.entity(tool).insert((
                Mesh3d(b.mesh.clone()),
                MeshMaterial3d(b.material.clone()),
                b.aabb,
                Visibility::Inherited,
            ));
        }
        // `gc_anim_walk : bVisible := False` (unit.script:6993) — вне работы
        // инструмента в руках нет вовсе.
        None => {
            commands.entity(tool).insert(Visibility::Hidden);
        }
    }
}

/// `Visibility` по флагу «показывать» (туман).
fn visibility(shown: bool) -> Visibility {
    if shown {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    }
}

/// Глубина ухода трупа в землю к возрасту `age`.
fn corpse_sink(age: f32) -> f32 {
    let t = ((age - (CORPSE_FADE_SECS - CORPSE_SINK_SECS)) / CORPSE_SINK_SECS).clamp(0.0, 1.0);
    -CORPSE_SINK_DEPTH * t * t
}

/// Трупы по `Interp::corpses`: VAT-меш с death-циклом (фаза от возраста),
/// затем уход в землю; классы без модели — прежний гаснущий диск.
#[allow(clippy::too_many_arguments)] // рендер-системе нужны все эти ресурсы
pub fn sync_corpses(
    mut commands: Commands,
    game: Res<Game>,
    fow: Res<FowRes>,
    relief: Res<ReliefRes>,
    mut scene_res: ResMut<SceneRes>,
    mut vat_res: ResMut<VatRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut mats: Query<&mut MeshMaterial3d<StandardMaterial>>,
    mut tfs: Query<&mut Transform>,
    mut vis: Query<&mut Visibility>,
) {
    let scene = &mut *scene_res;
    let vat = &mut *vat_res;
    ships::sync_wrecks(&mut commands, scene, vat, &game);
    let mut live: HashSet<u64> = HashSet::with_capacity(game.interp.corpses.len());
    for c in &game.interp.corpses {
        if scene.wrecks.contains_key(&c.key) {
            continue;
        }
        live.insert(c.key);
        // Труп под пеленой, как и живой юнит, РИСУЕТСЯ и гаснет ею
        // (`docs/spec/fog-of-war.md` §6.2). Прежний выключатель остаётся
        // только у аварийного диска: пелены на его материале нет.
        let shown = fow.shows_world(c.x, c.y);
        if let Some((ent, veiled)) = scene.corpse_ents.get(&c.key).map(|e| match *e {
            CorpseEnt::Vat { ent, .. } => (ent, true),
            CorpseEnt::Disk { ent, .. } => (ent, false),
        }) {
            if let Ok(mut v) = vis.get_mut(ent) {
                let want = if shown || veiled {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                };
                if *v != want {
                    *v = want;
                }
            }
        }
        match scene.corpse_ents.get(&c.key).copied() {
            Some(CorpseEnt::Vat { ent, class, slot }) => {
                let pose = vat.corpse_pose(&game.anim, c);
                if let Some(parts) = vat.corpse_parts_mut(class) {
                    parts.write(slot, vat_instance(pose, game.color_of(c.owner) as f32));
                }
                if let Ok(mut tf) = tfs.get_mut(ent) {
                    // Уход в землю считается ОТ земли, а не от нуля: труп на
                    // склоне лежит там, где упал ([`ReliefRes`]).
                    tf.translation.y = relief.y(c.x, c.y) + corpse_sink(c.age);
                }
            }
            Some(CorpseEnt::Disk { ent, bucket }) => {
                let want = ((c.age / CORPSE_FADE_SECS) * CORPSE_FADE_BUCKETS as f32)
                    .floor()
                    .clamp(0.0, (CORPSE_FADE_BUCKETS - 1) as f32) as u8;
                if bucket != want {
                    let key = MatKey::Corpse {
                        owner: c.owner,
                        fade_bucket: want,
                    };
                    let h = material(scene, &mut materials, key);
                    if let Ok(mut m) = mats.get_mut(ent) {
                        m.0 = h;
                    }
                    scene
                        .corpse_ents
                        .insert(c.key, CorpseEnt::Disk { ent, bucket: want });
                }
            }
            None => {
                let pose = vat.corpse_pose(&game.anim, c);
                let created = match vat.corpse_parts_mut(c.class) {
                    Some(parts) => {
                        let slot = parts.alloc();
                        let color = game.color_of(c.owner) as f32;
                        let inst = vat_instance(pose, color);
                        parts.write(slot, inst);
                        // Родитель несёт позу/уход в землю/видимость, дети —
                        // меши частей (обе части умирают в одном death-цикле).
                        let root = commands
                            .spawn((
                                GameEnt,
                                Transform::from_xyz(
                                    c.x,
                                    relief.y(c.x, c.y) + corpse_sink(c.age),
                                    c.y,
                                )
                                .with_rotation(Quat::from_rotation_y(c.yaw)),
                                // Пелена на материале — прятать нечего.
                                Visibility::Inherited,
                            ))
                            .id();
                        // Труп инструмента не держит: в `death` у крестьянина
                        // `bVisible := False` (`unit.script:6998`).
                        // У обломков нет самостоятельных колёс (N-C56 §5).
                        for b in parts.fixed().filter(|b| b.wheel.is_none()) {
                            let child = commands
                                .spawn((
                                    Mesh3d(b.mesh.clone()),
                                    MeshMaterial3d(b.material.clone()),
                                    MeshTag(slot),
                                    Transform::IDENTITY,
                                    b.aabb,
                                ))
                                .id();
                            commands.entity(root).add_child(child);
                        }
                        CorpseEnt::Vat {
                            ent: root,
                            class: c.class,
                            slot,
                        }
                    }
                    None => {
                        let bucket = ((c.age / CORPSE_FADE_SECS) * CORPSE_FADE_BUCKETS as f32)
                            .floor()
                            .clamp(0.0, (CORPSE_FADE_BUCKETS - 1) as f32)
                            as u8;
                        let key = MatKey::Corpse {
                            owner: c.owner,
                            fade_bucket: bucket,
                        };
                        let mesh = disk_mesh(scene, &mut meshes, c.class, c.radius);
                        let mat = material(scene, &mut materials, key);
                        let rot = Quat::from_rotation_y(c.yaw) * Quat::from_rotation_x(-FRAC_PI_2);
                        let ent = commands
                            .spawn((
                                GameEnt,
                                Mesh3d(mesh),
                                MeshMaterial3d(mat),
                                Transform::from_xyz(c.x, relief.y(c.x, c.y) + Y_CORPSE, c.y)
                                    .with_rotation(rot),
                                visibility(shown),
                            ))
                            .id();
                        CorpseEnt::Disk { ent, bucket }
                    }
                };
                scene.corpse_ents.insert(c.key, created);
            }
        }
    }
    scene.corpse_ents.retain(|k, ce| {
        let keep = live.contains(k);
        if !keep {
            let ent = match ce {
                CorpseEnt::Vat { ent, class, slot } => {
                    if let Some(parts) = vat.corpse_parts_mut(*class) {
                        parts.release(*slot);
                    }
                    *ent
                }
                CorpseEnt::Disk { ent, .. } => *ent,
            };
            commands.entity(ent).despawn();
        }
        keep
    });
}

#[cfg(test)]
mod fog_tests;

#[cfg(test)]
mod mask_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// N-C116: атлас масок стыка фильтруется точечно в обе стороны —
    /// `reftilealpha.mat:32-33` (`maNearest`/`miNearest`), мипы тоже.
    #[test]
    fn the_mask_atlas_is_sampled_nearest_like_the_original_material() {
        let d = ground_mask_sampler();
        assert_eq!(
            d.mag_filter,
            ImageFilterMode::Nearest,
            "magfilter = maNearest (:32)"
        );
        assert_eq!(
            d.min_filter,
            ImageFilterMode::Nearest,
            "minfilter = miNearest (:33)"
        );
        assert_eq!(
            d.mipmap_filter,
            ImageFilterMode::Nearest,
            "сглаживание с чёрного хода"
        );
        assert_eq!(d.address_mode_u, ImageAddressMode::Repeat);
        assert_eq!(d.address_mode_v, ImageAddressMode::Repeat);
    }

    /// Карта теней одна: два каскада с тапами оригинала дали бы разную
    /// ширину полутени по разные стороны границы каскадов (`shadow-9tap.md`
    /// §5, §8.4). Страж от молчаливого возврата второго каскада.
    #[test]
    fn sun_keeps_a_single_shadow_map() {
        assert_eq!(SUN_CASCADES, 1);
    }

    /// Дальняя граница каскадов обязана накрывать самую дальнюю ВИДИМУЮ
    /// землю при предельном зуме — и на рельефе тоже: за последним каскадом
    /// Bevy теней не рисует вовсе, а над оврагом видимый край земли уходит на
    /// 135.6 тайла вместо 128.97 на плоскости (ошибка круга 1).
    #[test]
    fn shadow_cascades_reach_the_far_edge_of_the_screen() {
        for low in [0.0f32, -2.964, -4.95, -7.914] {
            let far = crate::camera::visible_ground_depth(crate::camera::HEIGHT_MAX, low);
            let bound = far + SHADOW_DEPTH_MARGIN;
            assert!(bound > far, "low={low}: {bound} против {far}");
            // И не разъезжается: прежние 240 накрывали вшестеро больше земли.
            assert!(bound < far * 1.1, "low={low}: {bound} против {far}");
        }
        // Плоский расчёт круга 1 (132.97) НЕ накрывал ни овраг, ни воду.
        let flat = crate::camera::visible_ground_depth(crate::camera::HEIGHT_MAX, 0.0)
            + SHADOW_DEPTH_MARGIN;
        assert!(flat < crate::camera::visible_ground_depth(crate::camera::HEIGHT_MAX, -2.964));
    }

    /// Теневой объём накрывает ВСЮ видимую землю и НИЧЕГО сверх неё.
    ///
    /// Проверяется по определению камеры, а не по числу: ближняя граница
    /// обязана лежать перед ближним краем земли, дальняя — за дальним, и обе
    /// — на всём диапазоне зума и на всём рельефе. Дальше идёт цена промаха:
    /// диаметр ортобокса Bevy (диагональ среза фрустума,
    /// `bevy_light-0.19.0/src/cascade.rs:284-287`) и полутень земли
    /// `диаметр/256` тайла, которая из него следует.
    #[test]
    fn shadow_volume_hugs_the_visible_ground() {
        for h in [
            20.0f32,
            38.0,
            crate::camera::HEIGHT_MAX,
            crate::camera::ZOOM_MAX_HEIGHT,
        ] {
            for relief in [(0.0f32, 0.0f32), (-2.964, 2.964), (-4.95, 2.964)] {
                let (near, far) = shadow_volume(h, relief);
                let near_edge = crate::camera::visible_ground_near(h, relief.1);
                let far_edge = crate::camera::visible_ground_depth(h, relief.0);
                assert!(
                    near < near_edge,
                    "h={h} рельеф {relief:?}: {near} против {near_edge}"
                );
                assert!(
                    far > far_edge,
                    "h={h} рельеф {relief:?}: {far} против {far_edge}"
                );
                // И не разъезжается: объём — полоса видимой земли с запасом
                // по четыре тайла с каждой стороны, а не фрустум от носа.
                assert!((near - (near_edge - SHADOW_DEPTH_MARGIN)).abs() < 1e-3);
                assert!((far - (far_edge + SHADOW_DEPTH_MARGIN)).abs() < 1e-3);
            }
        }
        // Числа замера N-C75 на плоской карте: срез вдвое-втрое короче
        // прежнего (от носа камеры до потолка зума) — во столько же раз
        // мельче тексель карты теней и у́же полутень земли.
        let (near58, far58) = shadow_volume(crate::camera::HEIGHT_MAX, (0.0, 0.0));
        assert!((near58 - 91.06).abs() < 0.05, "{near58}");
        assert!((far58 - 132.97).abs() < 0.05, "{far58}");
        let (near38, far38) = shadow_volume(38.0, (0.0, 0.0));
        assert!((near38 - 58.28).abs() < 0.05, "{near38}");
        assert!((far38 - 88.50).abs() < 0.05, "{far38}");
    }

    /// Отсечение теневых caster'ов не имеет права срезать тень, попадающую в
    /// кадр, — и на РЕЛЬЕФЕ тоже: круг обязан накрыть углы кадра на дне
    /// оврага и на дне воды, а не только на нулевой плоскости.
    #[test]
    fn shadow_culling_keeps_every_caster_that_can_be_seen() {
        // 20 и 58 — `camera.cfg SphereHeightMin/Max`, 87 — расширенное отдаление.
        for h in [
            20.0f32,
            crate::camera::HEIGHT_MAX,
            crate::camera::ZOOM_MAX_HEIGHT,
        ] {
            for a in [4.0 / 3.0, 16.0 / 9.0, 32.0 / 9.0] {
                // Плоско, овраг, дно воды, предел формулы высот.
                for (low, high) in [
                    (0.0f32, 0.0f32),
                    (-2.964, 2.964),
                    (-4.95, 2.964),
                    (-7.914, 2.964),
                ] {
                    let (dy, r) = crate::camera::visible_ground_disc(h, a, (low, high));
                    let c = Vec2::new(0.0, dy);
                    // Пикинёр (1.757) и фрегат (6.47) — крайние высоты юнитов.
                    let reach = |tall: f32| (tall - low) * SHADOW_PER_HEIGHT + SHADOW_CASTER_SLACK;
                    for plane in [low, 0.0, high] {
                        for p in crate::camera::ground_corners(h, a, plane) {
                            assert!(
                                p.distance(c) <= r + reach(1.757),
                                "h={h} a={a} рельеф {low}..{high} плоскость {plane}"
                            );
                        }
                    }
                    // Юнит в точке фокуса — всегда caster.
                    assert!(Vec2::ZERO.distance(c) <= r + reach(1.757));
                    // А в трёхстах тайлах — уже нет, даже фрегат.
                    assert!(
                        Vec2::new(300.0, 0.0).distance(c) > r + reach(6.47) + SHADOW_CASTER_HYST,
                        "h={h} a={a}"
                    );
                }
            }
        }
    }

    /// Длина тени считается от РЕАЛЬНОЙ высоты класса, а не от константы:
    /// пикинёр с пикой 1.757, фрегат 6.47 (`model-scale.md:393-402`), и над
    /// водой (−4.95) фрегат кладёт тень на 17 тайлов — прежние 8 её резали.
    #[test]
    fn shadow_reach_grows_with_the_class_and_with_the_relief() {
        let reach = |tall: f32, low: f32| (tall - low) * SHADOW_PER_HEIGHT + SHADOW_CASTER_SLACK;
        assert!((SHADOW_PER_HEIGHT - SUN_DIR.x.hypot(SUN_DIR.z) / SUN_DIR.y).abs() < 1e-4);
        assert!(reach(1.757, 0.0) < 4.0, "{}", reach(1.757, 0.0));
        assert!(reach(6.47, 0.0) > 10.0, "{}", reach(6.47, 0.0));
        assert!(reach(6.47, -4.95) > 17.0, "{}", reach(6.47, -4.95));
        // Прежняя константа 8 накрывала только пехоту на сухой карте.
        assert!(reach(6.47, -4.95) > 8.0);
    }

    #[test]
    fn broken_alpha_atlas_logs_only_accepted_ground_layers() {
        use bevy::log::tracing_subscriber::{fmt, util::SubscriberInitExt};
        use std::{env, fs, path::Path, process, time::SystemTime};

        // У склона есть переход с травы на пляж и без файлов игры.
        let mut map = sim::map::Map::open(8, 8);
        for y in 0..=8 {
            map.set_height(0, y, sim::Fx::from_num(-4));
        }
        let hf = crate::render::water::HeightField::from_map(&map);

        // tracing-core 0.1.36 кеширует Interest на весь процесс. Если другой
        // тест первым дошёл до info! в bake_field без подписчика, он может
        // записать never даже после нашего set_default. Изолируем сам вызов.
        const CHILD_DIR: &str = "COSSACKS_TEST_BROKEN_ALPHA_DIR";
        // Метка дочернего запуска через фильтр libtest, не совпадающий с именем теста.
        const CHILD_MARKER: &str = "--skip=__cossacks_broken_alpha_child__";
        if let Some(dir) = env::var_os(CHILD_DIR) {
            assert!(
                env::args_os().any(|arg| arg == CHILD_MARKER),
                "{CHILD_DIR} задана извне, проверка лога требует родительского запуска"
            );
            let _guard = fmt()
                .without_time()
                .with_ansi(false)
                .with_writer(std::io::stdout)
                .finish()
                .set_default();
            let baked = bake_field(&hf, &[], &[], &[], Path::new(&dir), false);
            assert!(baked.blocks.is_empty());
            return;
        }

        let layers = ground_meshes(
            &hf,
            &crate::envnodes::DepositPits::default(),
            &[],
            None,
            &GroundAtlases::default(),
        );
        let masked = layers.iter().filter(|l| l.masked).count();
        assert!(masked > 0);

        // PID переиспользуется. Удаляем только созданный нами каталог,
        // после завершения дочернего процесса, в том числе при сбое теста.
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = env::temp_dir().join(format!("ground-mask-{}-{stamp}", process::id()));
        fs::create_dir(&dir).unwrap();
        let run = (|| {
            let textures = dir.join("data/terrain/tiles/textures");
            fs::create_dir_all(&textures)?;
            fs::write(textures.join("alpha.bmp"), b"BM")?;
            process::Command::new(env::current_exe()?)
                .args([
                    "--exact",
                    "scene::tests::broken_alpha_atlas_logs_only_accepted_ground_layers",
                    "--nocapture",
                    CHILD_MARKER,
                ])
                .env(CHILD_DIR, &dir)
                .output()
        })();
        fs::remove_dir_all(&dir).unwrap();
        let output = run.unwrap();
        assert!(output.status.success(), "{output:?}");
        let log = String::from_utf8(output.stdout).unwrap();
        assert!(
            log.contains(&format!(
                "(занято 0), мешей 0 из {}, стыков 0",
                layers.len()
            )),
            "{log}"
        );
        assert!(
            log.contains(&format!("(alpha.bmp), отброшено слоёв стыка: {masked}")),
            "{log}"
        );
        assert!(!log.contains(" (стык)×"), "{log}");
    }

    /// Разбор ландшафта вне потока кадра (N-P20) даёт ровно то же, что прежний
    /// путь в кадре: по четырёхугольнику на клетку карты и по мешу на блок
    /// текстур. Плоская карта — один блок травы, 4 вершины на клетку.
    ///
    /// Папки игры у теста нет, поэтому диффузка не декодируется, и блок из
    /// [`BakedField`] выпадает — это и есть вход запасного плоского квадрата
    /// ([`spawn_flat_ground`]): пустой `blocks` в заливке значит «текстур не
    /// нашлось», ровно как прежний `textured == false`.
    #[test]
    fn baked_field_keeps_a_quad_per_tile_and_empties_without_textures() {
        let map = sim::map::Map::open(8, 8);
        let hf = crate::render::water::HeightField::from_map(&map);
        let ground = ground_meshes(
            &hf,
            &crate::envnodes::DepositPits::default(),
            &[],
            None,
            &GroundAtlases::default(),
        );
        assert_eq!(ground.len(), 1, "плоская карта — один блок текстур");
        assert_eq!(ground[0].block, crate::render::water::TILE_GRASS);
        assert!(!ground[0].masked, "однородная карта — слоёв стыка нет");
        assert_eq!(ground[0].mesh.count_vertices(), 8 * 8 * 4);
        // Карта мельче куска — кусок ровно один, и ранг у единственного
        // блока нулевой.
        assert_eq!(ground[0].chunk, (0, 0));
        assert_eq!(ground[0].rank, 0);
        let baked = bake_field(
            &hf,
            &[],
            &[],
            &[],
            std::path::Path::new("нет-такой-папки"),
            false,
        );
        assert_eq!((baked.w, baked.h), (8.0, 8.0));
        assert!(baked.blocks.is_empty(), "без текстур блоков не остаётся");
        // Справочники окружения едут вместе с землёй: их считает ТОЛЬКО
        // задача, а кадр берёт готовое (круг 2 N-P20). Содержимое здесь не
        // проверяется — файловый кэш `asset-cache/patterns-mine.bin` не
        // привязан к папке игры и на машине с копией игры отдаёт штампы даже
        // по выдуманному пути; контракт «разбор ровно один» стережёт
        // `envnodes::tests::mine_patterns_are_parsed_in_one_place`.
    }

    /// Под юнитом, идущим КОРИДОРОМ ВЫХОДА, кисти нет вовсе: `visible :=
    /// not essential_birth` (`gui.script:3399`) — то же правило, что гасит
    /// кисть под фундаментом. Выделен он при этом или нет, значения не имеет:
    /// выделить его всё равно нельзя ([`client::logic::select`]).
    #[test]
    fn a_newborn_in_the_gate_has_no_brush() {
        let mut game = Game::new();
        game.side = Some(0);
        for selected in [false, true] {
            assert_eq!(
                unit_brush(&game, BrushSettings::default(), 0, selected, true),
                None,
                "кисть под рождающимся юнитом (selected = {selected})"
            );
            assert!(
                unit_brush(&game, BrushSettings::default(), 0, selected, false).is_some(),
                "а за воротами кисть есть"
            );
        }
    }

    /// N-C153. Проверяем дочернюю сущность после применения Commands,
    /// а не только закэшированную роль в UnitEnt.
    #[test]
    fn gate_exit_reveals_the_ring_on_the_same_unit() {
        use crate::brushes::Role;
        use crate::render::{tests::bare_batch, ClassParts};
        use sim::{Fx, V2};

        let ready = || {
            ClassVisual::Ready(Box::new(ClassParts {
                parts: vec![bare_batch(None)],
            }))
        };
        let mut world = sim::World::new(1, sim::Map::open(32, 32), sim::scenario::m1_classes());
        let id = world.spawn(0, 0, V2::new(Fx::from_num(10), Fx::from_num(10)));
        let mut game = Game::new();
        game.side = Some(0);
        game.interp.resync(client::logic::view_units(&world));
        game.interp.curr[0].birth = true;
        let mut mats = Assets::default();
        let brushes = BrushRes::for_unit_tests(&mut mats);
        let mut app = App::new();
        app.insert_resource(game)
            .insert_resource(mats)
            .insert_resource(brushes)
            .init_resource::<Assets<Mesh>>()
            .init_resource::<SceneRes>()
            .init_resource::<ReliefRes>()
            .init_resource::<VatRes>()
            .init_resource::<FowRes>()
            .init_resource::<SelRes>()
            .init_resource::<BrushSettings>()
            .add_systems(Update, sync_units);
        app.world_mut()
            .resource_mut::<VatRes>()
            .classes
            .push(ready());
        let unit = |app: &App| app.world().resource::<SceneRes>().ents[0].unwrap();
        let check = |app: &App, role: Role, visibility: Visibility| {
            let ent = unit(app);
            let ring = ent.ring.expect("нет сущности кольца");
            let w = app.world();
            assert_eq!(w.get::<ChildOf>(ring).unwrap().parent(), ent.root);
            assert_eq!(w.get::<Visibility>(ring), Some(&visibility));
            let mat = w.resource::<BrushRes>().brush(Brush::Ring(role)).unwrap();
            assert_eq!(
                w.get::<MeshMaterial3d<StandardMaterial>>(ring).unwrap().0,
                mat
            );
            ring
        };

        app.update();
        let root = unit(&app).root;
        assert!(matches!(unit(&app).body, Body::Vat { .. }));
        assert!(unit(&app).ring_brush.is_none());
        if let Some(ring) = unit(&app).ring {
            assert_eq!(
                app.world().get::<Visibility>(ring),
                Some(&Visibility::Hidden)
            );
        }
        app.world_mut().resource_mut::<Game>().interp.curr[0].birth = false;
        app.update();
        let ring = check(&app, Role::Friend, Visibility::Inherited);
        app.world_mut().resource_mut::<SelRes>().current.push(id);
        app.update();
        assert_eq!(check(&app, Role::Selected, Visibility::Inherited), ring);
        assert_eq!(unit(&app).root, root);

        // Слот заново используется, новое поколение ещё ждёт модель.
        app.world_mut().resource_mut::<Game>().interp.curr[0].alive = false;
        app.update();
        assert!(app.world().get_entity(ring).is_err());
        let v = &mut app
            .world_mut()
            .resource_mut::<Game>()
            .into_inner()
            .interp
            .curr[0];
        v.id.generation += 1;
        v.alive = true;
        v.birth = true;
        app.world_mut().resource_mut::<VatRes>().classes[0] = ClassVisual::Pending;
        app.update();
        assert!(matches!(unit(&app).body, Body::Disk { .. }));
        check(&app, Role::Friend, Visibility::Hidden);
        app.world_mut().resource_mut::<VatRes>().classes[0] = ready();
        app.update();
        app.update();
        assert!(matches!(unit(&app).body, Body::Vat { .. }));
        let next = check(&app, Role::Friend, Visibility::Hidden);
        app.world_mut().resource_mut::<Game>().interp.curr[0].birth = false;
        app.update();
        assert_eq!(check(&app, Role::Friend, Visibility::Inherited), next);
    }

    /// Кому какое кольцо: свой невыделенный — СИНЕЕ `highlight.friend`,
    /// свой выделенный — золотое `selection.friend`, союзник по КОМАНДЕ —
    /// серо-белое, остальные — красно-оранжевое (спека §3.2, §7 п. 2).
    ///
    /// Выделение чужого юнита в кольцо не переводится: у оригинала
    /// `bPicked` требует `myPlHnd = plHnd` (`gui.script:3397-3398`).
    #[test]
    fn unit_rings_follow_the_relation_to_the_observer() {
        let mut game = Game::new();
        // стороны 0 и 1 — одна команда, сторона 2 — чужая
        game.teams = vec![0, 0, 1];
        game.side = Some(0);
        fn mat(game: &Game, owner: u8, selected: bool) -> &'static str {
            unit_brush(game, BrushSettings::default(), owner, selected, false)
                .map(Brush::material)
                .unwrap()
        }
        assert_eq!(
            mat(&game, 0, false),
            "highlight.friend",
            "свой невыделенный"
        );
        assert_eq!(mat(&game, 0, true), "selection.friend", "свой выделенный");
        assert_eq!(mat(&game, 1, false), "highlight.ally", "союзник по команде");
        assert_eq!(mat(&game, 1, true), "highlight.ally", "союзника не пикнуть");
        assert_eq!(mat(&game, 2, false), "highlight.enemy", "чужая команда");
        assert_eq!(mat(&game, 2, true), "highlight.enemy", "врага не пикнуть");

        // Наблюдатель (side = None): врагов у него нет — все «союзники».
        game.side = None;
        assert_eq!(mat(&game, 0, false), "highlight.ally");
        assert_eq!(mat(&game, 2, true), "highlight.ally");
    }

    /// Кольцо юнита не зависит от масти игрока: цвет кисти кодирует ОТНОШЕНИЕ,
    /// а не сторону (спека §1, §7 п. 2).
    #[test]
    fn unit_ring_does_not_depend_on_player_colour() {
        let mut game = Game::new();
        game.teams = vec![0, 1];
        game.side = Some(0);
        let before = unit_brush(&game, BrushSettings::default(), 1, false, false);
        // перекрашиваем обе стороны — кисть обязана остаться прежней
        game.colors = vec![7, 4];
        let after = unit_brush(&game, BrushSettings::default(), 1, false, false);
        assert_eq!(before, after);
        assert_eq!(after.map(Brush::material), Some("highlight.enemy"));
    }

    /// Выключатель «Подсветка воинов» гасит кольцо у любого юнита.
    #[test]
    fn brush_option_hides_unit_rings() {
        let mut game = Game::new();
        game.teams = vec![0, 1];
        game.side = Some(0);
        let off = BrushSettings { under_units: false };
        for (owner, selected) in [(0, false), (0, true), (1, false)] {
            assert_eq!(unit_brush(&game, off, owner, selected, false), None);
        }
    }

    /// Стык блоков режется МАСКОЙ, а не ребром клетки: на настоящем узоре
    /// игры земля выходит слоями — нижний по клетке на всю карту и верхние
    /// со вторым набором UV. Это и есть ответ на «видны квадратики»
    /// (`docs/spec/ground-texture.md` §4).
    #[test]
    fn ground_layers_blend_the_seam_with_the_original_mask() {
        let dir = std::path::Path::new(r"D:\SteamLibrary\steamapps\common\Cossacks 3");
        let Some(base) = ground_base(dir) else {
            return; // копии игры нет — тест-наблюдатель молчит
        };
        let map = sim::map::Map::open(64, 64);
        let hf = crate::render::water::HeightField::from_map(&map);
        let layers = ground_meshes(
            &hf,
            &crate::envnodes::DepositPits::default(),
            &[],
            Some(&base),
            &GroundAtlases::default(),
        );
        assert!(
            layers.iter().filter(|l| !l.masked).count() > 1,
            "узор кладёт больше одного блока"
        );
        assert!(
            layers.iter().any(|l| l.masked),
            "у разных блоков обязан появиться слой стыка"
        );
        // Нижние слои вместе кроют карту РОВНО по клетке: ни дыр, ни нахлёста.
        let bottom: usize = layers
            .iter()
            .filter(|l| !l.masked)
            .map(|l| l.mesh.count_vertices() / 4)
            .sum();
        assert_eq!(
            bottom,
            64 * 64,
            "нижний слой — по четырёхугольнику на клетку"
        );
        // Верхний слой несёт второй набор UV: без него маску не выбрать.
        let top = layers.iter().find(|l| l.masked).expect("слой стыка");
        assert!(top.mesh.attribute(Mesh::ATTRIBUTE_UV_1).is_some());
        assert!(top.mesh.attribute(Mesh::ATTRIBUTE_UV_0).is_some());
        // 64×64 — четыре куска [`GROUND_CHUNK`], и ранг у блока ОДИН на все
        // его куски и на оба слоя: иначе прозрачные слои одной клетки
        // разъехались бы по очереди ([`ground_layer_bias`]).
        assert!(layers.iter().any(|l| l.chunk == (1, 1)), "куски 2×2");
        for l in &layers {
            let same = layers
                .iter()
                .find(|o| o.block == l.block)
                .expect("блок сам себе сосед");
            assert_eq!(
                l.rank, same.rank,
                "{}: ранг зависит только от блока",
                l.block
            );
        }
    }

    /// Куски кроют карту РОВНО ОДИН РАЗ и ничего не теряют: сумма вершин
    /// та же, что была у меша во всю карту, каждая клетка живёт ровно в
    /// одном куске и лежит в прямоугольнике своего куска.
    ///
    /// Карта 37×64 взята неполной по x нарочно: `w / GROUND_CHUNK` даёт 1, а
    /// кусков по x два — крайний шириной в пять клеток.
    #[test]
    fn ground_chunks_cover_every_cell_once_and_keep_the_vertex_count() {
        let (w, h) = (37u32, 64u32);
        let map = sim::map::Map::open(w, h);
        let hf = crate::render::water::HeightField::from_map(&map);
        let layers = ground_meshes(
            &hf,
            &crate::envnodes::DepositPits::default(),
            &[],
            None,
            &GroundAtlases::default(),
        );
        // Сухая карта без узора — один блок, значит по мешу на кусок.
        assert_eq!(layers.len(), 4, "2×2 куска по одному блоку");
        let total: usize = layers.iter().map(|l| l.mesh.count_vertices()).sum();
        assert_eq!(
            total,
            (w * h * 4) as usize,
            "вершин столько же, сколько было"
        );
        let mut seen: Vec<(u32, u32)> = Vec::new();
        for l in &layers {
            let bevy::mesh::VertexAttributeValues::Float32x3(pos) =
                l.mesh.attribute(Mesh::ATTRIBUTE_POSITION).expect("позиции")
            else {
                panic!("позиции — Float32x3");
            };
            let (cx, cy) = l.chunk;
            for q in pos.chunks_exact(4) {
                // Первая вершина четырёхугольника — левый верхний угол клетки.
                let (tx, ty) = (q[0][0] as u32, q[0][2] as u32);
                assert!(
                    tx >= cx * GROUND_CHUNK && tx < (cx + 1) * GROUND_CHUNK && tx < w,
                    "клетка {tx},{ty} вне куска {cx},{cy} по x"
                );
                assert!(
                    ty >= cy * GROUND_CHUNK && ty < (cy + 1) * GROUND_CHUNK && ty < h,
                    "клетка {tx},{ty} вне куска {cx},{cy} по y"
                );
                assert!(
                    !seen.contains(&(tx, ty)),
                    "клетка {tx},{ty} нарисована дважды"
                );
                seen.push((tx, ty));
            }
        }
        assert_eq!(seen.len(), (w * h) as usize, "покрыта вся карта");
    }

    /// Меш земли ПОВТОРЯЕТ высоты карты (`terrain-relief.md` §8, п. 8):
    /// вершина на `(tx, tz)` сидит ровно на `Map::height_at_vertex(tx, tz)`,
    /// а нормаль на склоне не смотрит вверх.
    ///
    /// Проверка нужна именно на КЛИЕНТЕ: ядро научилось класть рельеф
    /// (N-K86), а видно его только через этот меш.
    #[test]
    fn ground_mesh_repeats_the_map_heights_and_tilts_its_normals() {
        let (w, h) = (8u32, 8u32);
        let mut map = sim::map::Map::open(w, h);
        // Пандус: высота растёт по x на четверть тайла на клетку.
        for vy in 0..=h as i32 {
            for vx in 0..=w as i32 {
                map.set_height(vx, vy, sim::Fx::from_num(vx) / 4);
            }
        }
        let hf = crate::render::water::HeightField::from_map(&map);
        let layers = ground_meshes(
            &hf,
            &crate::envnodes::DepositPits::default(),
            &[],
            None,
            &GroundAtlases::default(),
        );
        let mut checked = 0usize;
        let mut tilted = 0usize;
        for l in &layers {
            let bevy::mesh::VertexAttributeValues::Float32x3(pos) =
                l.mesh.attribute(Mesh::ATTRIBUTE_POSITION).expect("позиции")
            else {
                panic!("позиции — Float32x3");
            };
            let bevy::mesh::VertexAttributeValues::Float32x3(nrm) =
                l.mesh.attribute(Mesh::ATTRIBUTE_NORMAL).expect("нормали")
            else {
                panic!("нормали — Float32x3");
            };
            for (p, n) in pos.iter().zip(nrm.iter()) {
                let want = map
                    .height_at_vertex(p[0] as i32, p[2] as i32)
                    .to_num::<f32>();
                assert!(
                    (p[1] - want).abs() < 1e-6,
                    "вершина ({}, {}): {} вместо {want}",
                    p[0],
                    p[2],
                    p[1]
                );
                checked += 1;
                if *n != [0.0, 1.0, 0.0] {
                    tilted += 1;
                }
            }
        }
        assert_eq!(checked, (w * h * 4) as usize, "проверены все вершины");
        assert_eq!(tilted, checked, "на пандусе вверх не смотрит ни одна");
        // Плоская карта остаётся плоской: нормаль «вверх», высота ноль.
        let flat = crate::render::water::HeightField::from_map(&sim::map::Map::open(w, h));
        let layers = ground_meshes(
            &flat,
            &crate::envnodes::DepositPits::default(),
            &[],
            None,
            &GroundAtlases::default(),
        );
        let bevy::mesh::VertexAttributeValues::Float32x3(nrm) = layers[0]
            .mesh
            .attribute(Mesh::ATTRIBUTE_NORMAL)
            .expect("нормали")
        else {
            panic!("нормали — Float32x3");
        };
        assert!(nrm.iter().all(|n| *n == [0.0, 1.0, 0.0]), "плоская земля");
    }

    /// Посадка объектов идёт по ТОМУ ЖЕ полю, что легло в меш земли
    /// (`AutoOffset = True`, `ocoTerrain`: `ref/refenv.prop:293-294`,
    /// `ref/refunit.prop:290-291`), а без поля — прежняя плоскость `y = 0`.
    #[test]
    fn relief_seats_objects_on_the_same_field_as_the_ground_mesh() {
        let mut map = sim::map::Map::open(8, 8);
        for vy in 0..=8i32 {
            for vx in 0..=8i32 {
                map.set_height(vx, vy, sim::Fx::from_num(vx) / 4);
            }
        }
        let hf = Arc::new(crate::render::water::HeightField::from_map(&map));
        let relief = ReliefRes(Some(hf.clone()));
        for vx in 0..=8i32 {
            assert_eq!(
                relief.y(vx as f32, 3.0),
                map.height_at_vertex(vx, 3).to_num::<f32>(),
                "вершина {vx}"
            );
        }
        // Между вершинами — билинейно, как `Map::height_at`.
        assert!(
            (relief.y(2.5, 3.0) - 0.625).abs() < 1e-6,
            "{}",
            relief.y(2.5, 3.0)
        );
        assert_eq!(
            ReliefRes::default().y(2.5, 3.0),
            0.0,
            "поля нет — плоскость"
        );
    }

    /// На границе кусков рельеф общий: соседние куски читают одно и то же
    /// поле высот, поэтому вершины на общем ребре совпадают ПОБИТОВО — щели
    /// между кусками взяться неоткуда.
    #[test]
    fn chunk_border_shares_the_relief_without_a_seam() {
        let (w, h) = (GROUND_CHUNK * 2, GROUND_CHUNK);
        let mut map = sim::map::Map::open(w, h);
        // Горка ровно на шве: вершины столбца `vx = GROUND_CHUNK` делят оба
        // куска.
        for vy in 0..=h as i32 {
            map.set_height(
                GROUND_CHUNK as i32,
                vy,
                sim::Fx::from_num(3) + sim::Fx::from_num(vy) / 8,
            );
        }
        let hf = crate::render::water::HeightField::from_map(&map);
        let layers = ground_meshes(
            &hf,
            &crate::envnodes::DepositPits::default(),
            &[],
            None,
            &GroundAtlases::default(),
        );
        let edge = |chunk: (u32, u32)| -> Vec<(u32, [f32; 3])> {
            let mut out = Vec::new();
            for l in layers.iter().filter(|l| l.chunk == chunk && !l.masked) {
                let bevy::mesh::VertexAttributeValues::Float32x3(pos) =
                    l.mesh.attribute(Mesh::ATTRIBUTE_POSITION).expect("позиции")
                else {
                    panic!("позиции — Float32x3");
                };
                for v in pos {
                    if v[0].to_bits() == (GROUND_CHUNK as f32).to_bits() {
                        out.push((v[2].to_bits(), *v));
                    }
                }
            }
            out.sort_by_key(|(z, _)| *z);
            out.dedup_by_key(|(z, _)| *z);
            out
        };
        let left = edge((0, 0));
        let right = edge((1, 0));
        assert!(!left.is_empty(), "у левого куска есть правое ребро");
        assert_eq!(left.len(), right.len(), "ребро одной длины");
        for ((_, a), (_, b)) in left.iter().zip(right.iter()) {
            assert_eq!(
                a[1].to_bits(),
                b[1].to_bits(),
                "высота шва: {a:?} против {b:?}"
            );
        }
        // И сама горка доехала: плоское ребро ничего бы не доказало.
        assert!(left.iter().any(|(_, v)| v[1] > 3.0), "рельеф на шве есть");
    }

    /// Ключ порядка прозрачных слоёв земли: строго отрицательный (земля
    /// уходит раньше воды и кистей), монотонный по рангу и с шагом больше
    /// диагонали куска — иначе центры разных кусков одного слоя перебили бы
    /// порядок блоков.
    #[test]
    fn ground_layer_bias_orders_ranks_below_every_other_transparent() {
        let ranks = 12u32;
        let mut prev = f32::NEG_INFINITY;
        for rank in 0..ranks {
            let b = ground_layer_bias(rank, ranks);
            assert!(b < 0.0, "ранг {rank}: {b} не отрицателен");
            assert!(b > prev, "ранг {rank}: {b} не больше {prev}");
            if rank > 0 {
                let step = b - prev;
                let diag = (GROUND_CHUNK as f32) * std::f32::consts::SQRT_2;
                assert!(step > diag, "шаг {step} не перекрывает диагональ {diag}");
            }
            prev = b;
        }
        // Вода и кисти идут с нулём — вся земля обязана уйти до них.
        assert!(ground_layer_bias(ranks - 1, ranks) < 0.0);
    }

    /// Нижний слой клетки выбирает ПОРЯДОК НАБОРА, а не большинство углов
    /// (`cossacks.exe` FUN_0077beb8 @ 0x0077beb8: список различных углов
    /// сортируется по возрастанию индекса, первый рисуется сплошной маской).
    ///
    /// Это и есть лекарство от оставшихся «квадратиков»: маски атласа не
    /// кроют клетку целиком, остаток досматривает нижний слой — и у соседних
    /// клеток он обязан быть один и тот же.
    #[test]
    fn bottom_layer_follows_the_library_order_not_the_majority() {
        // 0 — grass1, 1 — test8 (79 в наборе Summer), 2 — sandsea1 (93).
        let order = [0u32, 79, 93];
        // Три угла из четырёх — test8, но нижним обязан стать grass1.
        let (l, n) = cell_layers([1, 1, 1, 0], &order);
        assert_eq!((l[0], n), (0, 2), "нижний слой — блок с меньшим номером");
        assert_eq!(l[1], 1);
        // Соседняя клетка делит с первой ребро (углы test8, test8) и всё
        // равно берёт тот же нижний слой — стыку неоткуда взяться.
        let (r, _) = cell_layers([1, 1, 1, 0], &order);
        assert_eq!(r[0], l[0]);
        // Четыре разных блока — порядок строго по набору.
        let (q, n) = cell_layers([2, 1, 0, 2], &order);
        assert_eq!(n, 3);
        assert_eq!(q[..3], [0, 1, 2]);
        // Одноцветная клетка — один слой и никакой маски.
        let (s, n) = cell_layers([2, 2, 2, 2], &order);
        assert_eq!((s[0], n), (2, 1));
        // Блок вне набора (без копии игры) ложится ПОВЕРХ известных.
        let order = [0u32, u32::MAX - 1];
        let (t, _) = cell_layers([1, 1, 1, 0], &order);
        assert_eq!(t[0], 0);
    }

    /// Вариант маски зависит от КЛЕТКИ и не зависит от прогона: у оригинала
    /// он лежит в самой клетке, у нас его даёт хэш.
    #[test]
    fn mask_variant_is_stable_and_uses_both_halves() {
        assert_eq!(mask_variant(7, 9), mask_variant(7, 9));
        let ones = (0..64)
            .flat_map(|y| (0..64).map(move |x| mask_variant(x, y)))
            .filter(|&v| v == 1)
            .count();
        assert!(
            (1000..3096).contains(&ones),
            "оба варианта маски должны встречаться: {ones} из 4096"
        );
    }

    /// Базовый узор земли на НАСТОЯЩИХ файлах игры (планка `data`, допуск
    /// ноль): индексы набора и пиксели картинок обязаны сойтись с замером
    /// разведки (`docs/spec/revision-mapgen-vs-sim.md` §3.7).
    #[test]
    fn ground_base_reads_the_pattern_of_the_original() {
        let dir = std::path::Path::new(r"D:\SteamLibrary\steamapps\common\Cossacks 3");
        if !dir
            .join("data")
            .join("gen")
            .join("bitmap")
            .join("ext")
            .exists()
        {
            return; // копии игры нет — тест-наблюдатель молчит
        }
        let base = ground_base(dir).expect("узор и набор блоков читаются");
        // Порядковый номер в наборе `Summer` (`terrain.presets`).
        assert_eq!(base.blocks[0], "grass1");
        assert_eq!(base.blocks[1], "grass2");
        assert_eq!(base.blocks[78], "test7");
        assert_eq!(base.blocks[79], "test8");
        assert_eq!(base.blocks[93], "sandsea1");
        assert_eq!(base.pattern.w, 320);
        assert_eq!(base.pattern.h, 320);
        // Строки BMP лежат снизу вверх, `decode_bmp` их разворачивает: y = 0 —
        // ВЕРХНЯЯ строка картинки, как у `GetBitmapPixel` движка.
        assert_eq!(base.block(0, 0, 0.0), None); // индекс 0 — трава, замены нет
        assert_eq!(base.block(1, 0, 0.0), Some("test8"));
        assert_eq!(base.block(0, 1, 0.0), Some("test8"));
        assert_eq!(base.block(200, 200, 0.0), Some("test8"));
        // Высота вершины выбирает картинку: `h >= 0.1` — `tile_highground`.
        assert_eq!(base.block(0, 0, 0.5), Some("test7"));
        assert_eq!(base.block(4, 0, 0.5), Some("grass8"));
        // Карта крупнее картинки: за квадратом 321×321 остаётся трава.
        assert_eq!(base.block(400, 400, 0.0), None);

        // N-C123. Обе картинки адресуют блоки по индексу (loadtextureterrainfrombitmap.inc:32–41).
        // Пары rock1vf…rock9vs есть в обоих наборах (terrain.presets:59–76,191–208),
        // но ни один из 204800 пикселей поставочных узоров их не выбирает.
        let winter = importer::terrain::preset_blocks(dir, "Winter");
        for (i, name) in base.blocks[53..71].iter().enumerate() {
            let axis = if i % 2 == 0 { "vf" } else { "vs" };
            assert_eq!(*name, format!("rock{}{axis}", 1 + i / 2));
            assert_eq!(winter[53 + i], client::logic::season::winter_block(name));
        }
        for high in [false, true] {
            for (index, count) in base.pattern.histogram(high) {
                assert!(!(53..71).contains(&index), "high={high} {index}: {count}");
            }
        }
    }

    /// N-C123. На крутых склонах texturemap.inc:577–608 назначает обычные
    /// блоки rock*. Проверяем имя и канал маски на готовом слое меша.
    #[test]
    fn steep_rock_layers_follow_the_tile_selected_by_the_script() {
        let pits = crate::envnodes::DepositPits::default();
        let mut rocky = [false; 64];
        rocky[4 * 8 + 4] = true;
        for (dx, dy, height, expected) in [
            (1, 0, 1, "rock4"),
            (1, 1, 1, "rock4"),
            (0, 1, 1, "rock1"),
            (-1, 1, 1, "rock7"),
            (-1, 0, 1, "rock3"),
            (0, -1, 1, "rock4"),
            (0, 1, 3, "rock8"),
        ] {
            let mut map = sim::map::Map::open(8, 8);
            map.set_height(4, 4, sim::Fx::from_num(height));
            if dx != 0 {
                map.set_height(4 - dx, 4, sim::Fx::from_num(4));
            }
            if dy != 0 {
                map.set_height(4, 4 - dy, sim::Fx::from_num(4));
            }
            let hf = crate::render::water::HeightField::from_map(&map);
            let layers = ground_meshes(&hf, &pits, &rocky, None, &GroundAtlases::default());
            let mut masked = layers.iter().filter(|layer| layer.masked);
            let rock = masked.next().expect("стык с травой");
            assert_eq!(rock.block, expected, "dx={dx}, dy={dy}, h={height}");
            assert!(rock.mesh.contains_attribute(Mesh::ATTRIBUTE_UV_1));
            assert!(masked.next().is_none());
        }
    }

    #[test]
    fn tile_uv_follows_ts_double_and_is_continuous_in_both_directions() {
        let asymmetric = TileLayout {
            rows: 2,
            cols: 4,
            tile_size: 128,
        };
        // x=1, h−y=3. Деление второй координаты по модулю Cols дало бы
        // неверный результат при h−y=3. Масштаб DDS на координаты не влияет.
        assert_eq!(tile_uv(asymmetric, 1, 5, 8), ([0.5, 0.5], [1., 0.25]));
        assert_eq!(tile_uv(asymmetric, 0, 0, 8), ([0., 0.25], [0.5, 0.]));
        for n in [2, 8, 16, 32] {
            let layout = TileLayout {
                rows: n,
                cols: n,
                tile_size: 64,
            };
            let mut seen = vec![false; (n * n) as usize];
            for y in 0..n {
                for x in 0..n {
                    let (a, b) = tile_uv(layout, x, y, 128);
                    let slot = (b[1] * n as f32) as u32 * n + (a[0] * n as f32) as u32;
                    assert!(!seen[slot as usize]);
                    seen[slot as usize] = true;
                    assert_eq!(b[0] % 1., tile_uv(layout, x + 1, y, 128).0[0] % 1.);
                    assert_eq!(b[1] % 1., tile_uv(layout, x, y + 1, 128).0[1] % 1.);
                    assert_eq!((a, b), tile_uv(layout, x + n, y + n, 128));
                }
            }
            assert!(seen.into_iter().all(|v| v));
        }
    }

    #[test]
    fn ground_mesh_uses_the_layout_of_each_layer_without_changing_the_mask() {
        use bevy::mesh::VertexAttributeValues::Float32x2;
        let mut map = sim::map::Map::open(8, 8);
        for y in 0..=8 {
            map.set_height(0, y, sim::Fx::from_num(-4));
        }
        let hf = crate::render::water::HeightField::from_map(&map);
        let pits = crate::envnodes::DepositPits::default();
        let mut atlases = GroundAtlases::default();
        let before = ground_meshes(&hf, &pits, &[], None, &atlases);
        let shore = before.iter().find(|l| l.masked).unwrap().block;
        assert!(shore.starts_with("sandsea"));
        // Отдельная сетка песка в тесте гарантирует разные шаги на одном стыке.
        atlases.layouts.insert(
            shore.to_owned(),
            TileLayout {
                rows: 2,
                cols: 2,
                tile_size: 64,
            },
        );
        let after = ground_meshes(&hf, &pits, &[], None, &atlases);
        assert_eq!(after.len(), before.len());
        for (new, old) in after.iter().zip(&before) {
            let Some(Float32x2(uv)) = new.mesh.attribute(Mesh::ATTRIBUTE_UV_0) else {
                panic!("UV0");
            };
            let step = if new.block == shore { 0.5 } else { 0.125 };
            for quad in uv.chunks_exact(4) {
                assert_eq!(quad[1][0] - quad[0][0], step);
                assert_eq!(quad[0][1] - quad[3][1], step);
            }
            if new.masked {
                let mask = |mesh: &Mesh| match mesh.attribute(Mesh::ATTRIBUTE_UV_1) {
                    Some(Float32x2(v)) => v.clone(),
                    _ => panic!("UV1"),
                };
                assert_eq!(mask(&new.mesh), mask(&old.mesh));
            }
        }
    }

    #[test]
    fn tile_uv_resolves_the_season_before_selecting_layout() {
        let dir = std::path::Path::new(r"D:\SteamLibrary\steamapps\common\Cossacks 3");
        if !dir.join("data/terrain/tiles/tiles.lib").exists() {
            return;
        }
        let mut atlases = GroundAtlases {
            layouts: importer::terrain::tile_layouts(dir),
            winter: false,
        };
        for winter in [false, true] {
            atlases.winter = winter;
            for (block, n) in [
                ("grass1", 8),
                ("sand1", 2),
                ("sand4", 2),
                ("sandsea1", 8),
                ("test10", if winter { 8 } else { 16 }),
                ("test11", if winter { 8 } else { 32 }),
            ] {
                let layout = atlases.layout(block);
                assert_eq!(
                    (layout.rows, layout.cols),
                    (n, n),
                    "{block}, winter={winter}"
                );
            }
        }
    }
}
