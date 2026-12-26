//! Рендер объектов окружения (`client.env-render`): деревья, камни, залежи.
//!
//! Генератор передаёт породу и при наличии матрицу каждого объекта штампа.
//! Клиент подбирает объект окружения и печёт его меш из Steam-копии, как здания
//! ([`crate::buildings`]): оси и масштаб — `to_bevy` × `DefaultScale` объекта
//! из его `.prop` (`docs/spec/model-scale.md`).
//!
//! # RandomMeshName хэшем координат
//!
//! У 60 env-объектов игры `RandomMeshName = True`: сосна — четыре меша
//! `pine1..pine4`, камень — `landstone1..landstone4`. Движок выбирает вариант
//! случайно, но нам случайность запрещена (рассинхрон между узлами клиента),
//! поэтому вариант — чистая функция КООРДИНАТ узла (`env_hash`): лес
//! разнообразен, но одинаков на всех машинах и переживает лечение снапшотом.
//! Хэш даёт поворот и разброс размера без матрицы, а с матрицей — только
//! выбор внутри половины вилки для выбросов масштаба (N-C127).
//!
//! # Пень вместо дерева
//!
//! Срубленное дерево не исчезает и не падает: тот же объект переключается на
//! актёр и меш `pinestump<ind>` (`env/env.inc/ontagstates.inc:65-66`) и на
//! материал `pinestump` (`:68`); спека `wood-stone-gathering.md` §6.5.
//! Ядро отдаёт это одним флагом
//! `ResourceNode::stump`; вариант меша `pinestump1..4` (10/20/50/20 %) и
//! добавочный масштаб варианта 1 у нас, как и всё остальное здесь, — чистая
//! функция координат, а не `random`. Масштаб НАСЛЕДУЕТСЯ от дерева: подмена
//! актёра его не пересчитывает.
//!
//! Туман: объект окружения нейтрален и не двигается — виден в разведанной зоне
//! (как «память» построек) и скрыт в неразведанной. Переставляем `Visibility`
//! только на смене состояния клетки.
//!
//! # Залежь — не меш, а ШТАМП
//!
//! Золото/железо/уголь в оригинале ставятся паттерном из `pattern.lib`:
//! воронка `minegold.osm` (один и тот же меш на три ресурса, различие только в
//! текстуре) плюс 6…14 кустов, подорожников, папоротников и ёлочек — каждый со
//! СВОИМ, записанным в таблице поворотом и масштабом
//! (`docs/spec/nature-deposits.md` §3.1, §4.1). Никакой случайности в штампе
//! нет: угол воронки жёстко задан ресурсом (золото 0°, железо −90°, уголь
//! +100°), масштаб — 0.3152 (у угля 0.3231).
//!
//! Поэтому узел-залежь рождает не одну сущность, а КОРЕНЬ без меша (он же
//! носитель тумана) и по ребёнку на объект штампа. Меш объекта штампа печётся
//! в МОДЕЛЬНЫХ единицах (масштаб 1), а размер даёт `Scaling` паттерна: он уже
//! полный, а не множитель к `DefaultScale`.
//!
//! # Поле пшеницы — меш один, а материал меняется
//!
//! Клетка поля (`RES_FOOD`) — тот же одиночный env-объект, но с двумя
//! особенностями (`docs/spec/field-growth.md`):
//!
//! * её ВИД меняется по ходу жизни, и меняется ровно материал: `field1..field4`
//!   за 87.5 с роста, `field` у созревшего, `field5`/`field6` по мере
//!   объедания, `field7` — жнивьё. Меш при этом не трогается никогда (§6.5).
//!   Имя материала считает чистая функция [`client::logic::field::material`];
//! * рисуется она БЕЗ ОСВЕЩЕНИЯ: `Ambient = 0`, `Diffuse = 0`,
//!   `Emission = 0.78125` (у созревшего — тёплое (0.91, 0.855, 0.765)),
//!   `env.mat:74-91`. Тени и время суток на пшеницу не действуют. Эмиссия —
//!   sRGB-число, в наш линейный конвейер она входит как `E^2.2`
//!   ([`emission_to_linear`]).
//!
//! Под клеткой лежит декаль `envfieldd` (2.812 тайла) — вспаханное пятно; она
//! шире шага решётки 1.6981, поэтому 49 клеток дают СПЛОШНУЮ пашню, а не
//! квадратики (§3.2). Угол пятна в оригинале — бросок монеты, причём свой на
//! сервере и на клиенте (`writenewp.inc:25`, `readnewp.inc:43`), то есть
//! заведомо не синхронизирован; у нас монету бросает тот же хэш координат.
//!
//! В СИМ яму мы не копаем (решение владельца «Рельеф-1»): у всех пятнадцати
//! паттернов залежей поле высот нулевое (`docs/spec/terrain-relief.md` §3.5),
//! проходимость и рельеф ядра не трогаются. Но КАРТИНКУ то же решение
//! разрешает поправить локально, и без этого залежи нет вовсе: 69 % видимой
//! сверху площади чаши лежит ниже нуля, и сплошная плоскость земли срезает всю
//! каменную укладку. Поэтому меш земли под воронкой продавливается —
//! [`DepositPits`], профиль снимается с вершин живого `minegold.osm`.

use crate::fow::FowRes;
use crate::game::Game;
use crate::render::{FogVeil, FogVeilRes, FoggedMaterial};
use crate::{GameDirRes, GameEnt};
use bevy::asset::RenderAssetUsages;
use bevy::image::{CompressedImageFormats, ImageSampler, ImageType};
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::Face;
use bevy::tasks::{block_on, poll_once, AsyncComputeTaskPool, Task};
use client::logic::field::{self, FieldMat};
use client::logic::fow::{Vis, HIDE_MARGIN_TILES};
use client::logic::season;
use client::vat::to_world;
use sim::economy::{RES_COAL, RES_FOOD, RES_GOLD, RES_IRON, RES_STONE, RES_WOOD};
use std::collections::HashMap;

mod stamp;

/// Узел → sid объекта окружения игры (`data/objects/env`).
///
/// Решает ПОРОДА, а не вид ресурса. Генератор оригинала ставит штампом
/// конкретный объект — сосну `pine1`, сосенку `pinesmall1`, ель `spruce1`,
/// ёлочку `firsmall1`, дуб `oak`, сухостой `pinedry1`, россыпь `stones3` — и
/// порода приезжает в узле индексом таблицы `data::patterns::ENV_ART`
/// ([`sim::economy::ResourceNode::art`]). Имя `.prop` с `BaseName` совпадает
/// не всегда: `pine1` лежит в `pine.prop`, `smallstones.2` — в
/// `smallstones2.prop`, поэтому таблица держит оба имени.
///
/// Фолбэк по виду ресурса остаётся для узлов БЕЗ породы: залежи и поля (у них
/// объект задан видом), одиночные узлы редактора и сценариев, карты из
/// синтетических штампов и старые реплеи. До этого фолбэк работал ВСЕГДА — и
/// весь лес карты выходил из одной сосны, а весь камень из `landstone`,
/// которого в ресурсных штампах игры нет вовсе (баги владельца 11 и 12).
fn env_sid(kind: u8, art: u16) -> Option<&'static str> {
    if matches!(kind, RES_WOOD | RES_STONE) {
        if let Some(prop) = data::patterns::art_prop(art) {
            return Some(prop);
        }
    }
    match kind {
        RES_FOOD => Some("field"),
        RES_WOOD => Some("pine"),
        RES_STONE => Some("landstone"),
        RES_GOLD => Some("minegold"),
        RES_IRON => Some("mineiron"),
        RES_COAL => Some("minecoal"),
        _ => None,
    }
}

/// Стабильный ключ вариативности от координат узла (splitmix64-финализатор):
/// одинаков между узлами клиента, переживает лечение снапшотом. Квант 1/16
/// тайла гасит дрожание float. Финализатор нужен ради РАВНОГО распределения
/// младших битов: на целых координатах простой FNV-1a давал бы `% 4` только
/// два значения из четырёх (лес из двух видов деревьев вместо четырёх).
pub(crate) fn env_hash(x: f32, y: f32) -> u64 {
    let qx = (x * 16.0).round() as i64 as u64;
    let qy = (y * 16.0).round() as i64 as u64;
    let mut h = qx.wrapping_mul(0xff51_afd7_ed55_8ccd) ^ qy.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 31;
    h
}

/// Вид ресурса — залежь (штамп из паттерна), а не одиночный меш.
fn is_deposit(kind: u8) -> bool {
    matches!(kind, RES_GOLD | RES_IRON | RES_COAL)
}

/// Объект пня: срубленное дерево ЛЮБОЙ породы переключается на актёр
/// `pinestump` (`env/env.inc/ontagstates.inc:65-66`) — даже дуб и берёза
/// становятся сосновым пнём (`nature-deposits.md` §3.7).
const STUMP_SID: &str = "pinestump";

/// Вариант пня по броску оригинала (`ontagstates.inc:52-63`):
/// `> 0.9 → 2`, `> 0.7 → 3`, `> 0.20 → 1`, иначе `4` — то есть
/// 10 % / 20 % / 50 % / 20 %. Возвращается НОМЕР меша `pinestump<ind>` (1..4),
/// индекс варианта актёра — на единицу меньше.
fn stump_ind(roll: f32) -> usize {
    if roll > 0.9 {
        2
    } else if roll > 0.7 {
        3
    } else if roll > 0.20 {
        1
    } else {
        4
    }
}

/// Бросок выбора пня из хэша координат. У оригинала это независимый `random`,
/// у нас — свой срез битов: 0..16 против поворота (20..36) и разброса размера
/// (40..56); со ВТОРЫМ броском (56..64, [`stump_scale_factor`]) он тоже не
/// пересекается. С вариантом МЕША дерева срез общий (тот берёт младшие биты
/// через `% variants`), но это и не важно: дерева на экране больше нет, а
/// одно и то же значение хэша попадает в два независимых распределения — 4
/// варианта сосны и 10/20/50/20 % пня.
fn stump_roll(h: u64) -> f32 {
    (h & 0xffff) as f32 / 65535.0
}

/// Второй бросок: у варианта 1 масштаб домножается на `0.8 + random·0.5`
/// (`ontagstates.inc:69-74`, бросок `:71`). Берём старший байт хэша — он не занят ничем.
fn stump_scale_factor(ind: usize, h: u64) -> f32 {
    if ind != 1 {
        return 1.0;
    }
    0.8 + (h >> 56 & 0xff) as f32 / 255.0 * 0.5
}

/// Угол воронки залежи, ГРАДУСЫ — на случай, если `pattern.lib` не прочитался
/// (`nature-deposits.md` §3.2: золото 0°, железо −90°, уголь +100°).
fn funnel_yaw_deg(kind: u8) -> f32 {
    match kind {
        RES_IRON => -90.0,
        RES_COAL => 100.0,
        _ => 0.0,
    }
}

/// Базовый разворот меша ОКРУЖЕНИЯ относительно направления объекта — та же
/// величина, что [`crate::buildings::MESH_YAW_OFFSET`] у зданий, и по той же
/// причине: `vat::to_bevy` композирован с разворотом на 180°, выверенным по
/// ЮНИТАМ (их «перёд» — −Y игры), а статический реквизит GSC ориентирован
/// иначе. Проверяется силуэтом воронки: у золота угол 0°, и её «корона»
/// трещин на нашем кадре должна лечь как на `obs.z01-default.png`.
const ENV_YAW_OFFSET: f32 = std::f32::consts::PI;

/// `DefaultRollAngle = 45` клетки поля (`field.prop:149`) — ровно тот угол, на
/// который `_unit_DoSeedWheat` разворачивает решётку 7×7 (`unit.script:6494`),
/// поэтому патчи ложатся встык и дают сплошной массив, а не косую клетку.
///
/// Знак: поворот игры идёт в плоскости (x, z) от +X к +Z (так же считает
/// `sim::field::rotate45`), а `Quat::from_rotation_y` вертит от +X к −Z —
/// отсюда минус. Вместе с [`ENV_YAW_OFFSET`] это даёт 135°: модельная ось +X
/// объекта (после `vat::to_bevy` она смотрит в −X мира) ложится вдоль шага
/// решётки.
const FIELD_ROLL_DEG: f32 = 45.0;

/// `scale` вызова `_misc_PlaceFieldDecal(gohnd, 60, …)` (`writenewp.inc:26`):
/// сторона пятна = `60 · DefaultScale · 1.3 = 2.8119663` тайла
/// (`misc.script:4299-4300`).
const FIELD_DECAL_SCALE: f32 = 60.0;

/// Готовые Bevy-ассеты одного варианта объекта окружения.
#[derive(Clone)]
struct EnvAssets {
    mesh: Handle<Mesh>,
    material: Handle<FoggedMaterial>,
    /// Досягаемость модели в тайлах при единичном масштабе ([`mesh_reach`]).
    reach: f32,
}

/// Модель окружения, разобранная ВНЕ ПОТОКА КАДРА (кирпич N-P18): всё, что
/// строится без доступа к хранилищам ассетов. В кадре останется `Assets::add`.
struct BuiltEnv {
    mesh: Mesh,
    /// Диффузка; `None` — текстуры нет либо не читается.
    image: Option<Image>,
    /// Материал объекта из `.mat` игры ([`material_of`]): смешивание,
    /// отсечение граней и `FrontProperties` — числа света классов
    /// `Default`/`None` (`crate::render::FogVeil::lit`).
    mat: importer::text::MaterialInfo,
    /// Досягаемость модели ([`mesh_reach`]) — считается здесь, вне потока
    /// кадра: это проход по всем вершинам меша.
    reach: f32,
}

/// Ячейка кэша моделей окружения.
enum ModelSlot {
    /// Разбор заказан и идёт вне потока кадра.
    Loading,
    /// Разобрано; `None` — модель не загрузилась, узел не рисуется.
    Ready(Option<EnvAssets>),
}

/// Ответ кэша моделей. `Wait` — разбор ещё идёт: узел подождёт следующего
/// кадра, сущность ему не создаётся (иначе она осталась бы без меша навсегда).
enum Lookup {
    Wait,
    Ready(Option<EnvAssets>),
}

/// Куда положить разобранную модель, когда задача закончится.
#[derive(Clone)]
enum EnvJob {
    /// Дерево, камень, залежь: sid объекта и вариант меша.
    Node(&'static str, usize),
    /// Пень `pinestump<ind>`.
    Stump(usize),
    /// Объект штампа залежи: sid и вариант меша.
    Stamp(String, usize),
}

/// Живой слот узла в сцене (индекс = слот `World::nodes`).
struct EnvSlot {
    generation: u32,
    entity: Entity,
    vis: Vis,
    /// Вид ресурса — ловит редкую перезапись слота узлом другого вида.
    kind: u8,
    /// Дерево уже срублено: меш и материал у пня другие, поэтому смена флага
    /// пересоздаёт сущность.
    stump: bool,
    /// Только поле: сущность патча пшеницы и материал, который на ней сейчас
    /// стоит. Меняется фаза — меняем ТОЛЬКО материал, меш остаётся (§6.5).
    patch: Option<(Entity, FieldMat)>,
    /// Досягаемость узла в тайлах ([`hide_margin`]): глубже неё сущность
    /// снимается со сцены незаметно — ни силуэта, ни ТЕНИ на свету.
    reach: f32,
}

/// Профиль породы окружения: сколько вариантов меша и `scaleproperty`
/// объекта.
#[derive(Clone, Copy)]
struct KindInfo {
    variants: usize,
    scale: importer::ObjectScale,
}

/// Сущность декоративного объекта: он не умирает и не меняется, поэтому в
/// слоте только адрес и видимость — ни поколения, ни вида, ни пня.
#[derive(Clone, Copy)]
struct DecorSlot {
    entity: Entity,
    vis: Vis,
    /// Досягаемость модели декора ([`hide_margin`]).
    reach: f32,
}

/// Сущности узлов по слотам `World::nodes` + кэши моделей и профилей.
#[derive(Resource, Default)]
pub struct EnvRes {
    ents: Vec<Option<EnvSlot>>,
    /// Сущности декора по слотам `World::decor` ([`sync_decor`]).
    decor_ents: Vec<Option<DecorSlot>>,
    /// (sid объекта, вариант меша 0..variants) → ассеты. Ключ — sid, а не
    /// вид ресурса: у одного «дерева» пород больше сорока.
    models: HashMap<(&'static str, usize), ModelSlot>,
    /// Профиль ПОРОДЫ: число вариантов и масштаб (из `.prop` один раз).
    kinds: HashMap<&'static str, KindInfo>,
    /// Пятнадцать штампов залежей из `pattern.lib`; `Some(пусто)` — библиотека
    /// не прочиталась, дальше идём одной воронкой.
    patterns: Option<Vec<importer::pattern::Pattern>>,
    /// (sid объекта штампа, вариант меша) → ассеты. Меш здесь в МОДЕЛЬНЫХ
    /// единицах (масштаб 1): размер объекту задаёт `Scaling` паттерна.
    stamp_models: HashMap<(String, usize), ModelSlot>,
    /// sid объекта штампа → число вариантов меша (`RandomMeshName`).
    stamp_variants: HashMap<String, usize>,
    /// sid объекта окружения → коробка пика из его `.prop`
    /// ([`pick_box`]). Читается раз на вид, как и всё остальное из `.prop`.
    pick_boxes: HashMap<String, client::logic::pick::HitBox>,
    /// Поле: вариант меша (`field1/2/3.osm`) → готовый меш. Материал сюда не
    /// входит — он у поля живёт отдельно и меняется по фазе.
    field_meshes: HashMap<usize, Option<Handle<Mesh>>>,
    /// Поле: стадия → материал (текстура `field*.dds` + эмиссия из `env.mat`).
    field_mats: HashMap<FieldMat, Option<Handle<FoggedMaterial>>>,
    /// Поле: квад декали `envfieldd` — один на все клетки карты.
    field_decal: Option<Option<EnvAssets>>,
    /// Пень: номер меша `pinestump<ind>` (1..4) → ассеты. Отдельно от
    /// [`Self::models`], потому что печётся в масштабе ДЕРЕВА, а не своём.
    stump_models: HashMap<usize, ModelSlot>,
    /// Разбор моделей окружения вне потока кадра (N-P18): задача и адрес, по
    /// которому лечь готовому.
    jobs: Vec<(EnvJob, Task<Option<BuiltEnv>>)>,
    /// Заказы, ждущие свободного места среди [`ENV_MAX_JOBS`].
    queue: std::collections::VecDeque<EnvRequest>,
    /// Зимняя ли карта ([`client::Game::winter`], `GetSeasonType = 2`).
    /// Ставится кадром из зеркала мира ([`sync_env_nodes`]) и читается всем,
    /// что печёт диффузку: у сезонного материала зимой своя картинка
    /// (`UseSeasonMaterial`, [`client::logic::season::winter_texture`]), у
    /// поля — свой набор с суффиксом `w` (`ontagstates.inc:92-94`).
    winter: bool,
    /// Сколько объектов карты ещё ЖДУТ рождения по временной причине: не
    /// приехали справочники, разбирается модель, кончился бюджет кадра.
    /// `None` — обхода ещё не было. По нулю здесь гаснет экран загрузки
    /// ([`crate::loading`]), см. [`Self::env_complete`].
    pending: Option<u32>,
}

/// Справочники окружения, посчитанные ВНЕ потока кадра (кирпич N-P20).
///
/// Зачем они здесь, а не лениво в кадре, как было. `importer` держит ОДИН
/// мьютекс на индекс файлов игры и НЕ ОТПУСКАЕТ его на время обхода папки
/// (`importer/src/text.rs:280-292`, комментарий там прямой: «параллельная
/// задача разбора лучше подождёт готовый индекс»). Пока ландшафт считался в
/// кадре, кадр доходил до узлов ПОСЛЕ него и заставал индекс построенным.
/// Стоило унести ландшафт в задачу — кадр стал приходить на 280 мс раньше,
/// ровно в разгар обходов, и первая же залежь вставала на мьютексе: замер
/// круга 1 N-P20 дал `env: штамп залежи` 5.4 → 138.5 и 339.0 мс, то есть
/// один-два обхода `data/actors` (118…185 мс каждый, §10.4 п. 4).
///
/// Поэтому всё, что кадр спрашивал у `importer` при РОЖДЕНИИ узла, считается
/// в задаче и приезжает готовым: штампы залежей, число вариантов меша у их
/// объектов и профиль вида. Ждать в задаче на том же мьютексе можно сколько
/// угодно — она не в кадре.
#[derive(Default)]
pub struct EnvWarm {
    /// Пятнадцать штампов залежей из `pattern.lib`.
    pub patterns: Vec<importer::pattern::Pattern>,
    /// sid объекта штампа → число вариантов меша (`RandomMeshName`).
    stamp_variants: Vec<(String, usize)>,
    /// sid породы → её профиль (число вариантов меша и масштаб из `.prop`).
    kinds: Vec<(&'static str, KindInfo)>,
}

impl EnvRes {
    /// Принять справочники, посчитанные задачей земли. Уже занятый ключ не
    /// переписывается: синхронный путь мог успеть раньше.
    pub fn take_warm(&mut self, w: EnvWarm) {
        if self.patterns.is_none() {
            self.patterns = Some(w.patterns);
        }
        for (sid, n) in w.stamp_variants {
            self.stamp_variants.entry(sid).or_insert(n);
        }
        for (sid, info) in w.kinds {
            self.kinds.entry(sid).or_insert(info);
        }
    }

    /// Приехали ли справочники. Пока нет — узел ждёт кадра, а не идёт
    /// спрашивать `importer` из потока кадра (см. [`EnvWarm`]).
    pub fn env_ready(&self) -> bool {
        self.patterns.is_some()
    }

    /// Окружение карты выставлено целиком: обход был и никто больше не ждёт
    /// ни справочников, ни модели, ни бюджета.
    ///
    /// Это условие экрана загрузки. У оригинала мир строится ДО партии и
    /// целиком: `LoadPatterns` и расстановка штампов идут под полосой
    /// `progressbar.loadingenvironment` (`dogenerate.inc:1284-1288`), актёры и
    /// материалы — под `progressbar.loadingtextures`
    /// (`_misc_PreloadTextures`, `miscext2.script:885-894`), и только потом
    /// `Generation finished`. Догрузки на ходу у него нет вовсе: в TIMER-логах
    /// живых партий владельца этап `Adding patterns` занимает до 2 мин 41 с,
    /// и всё это время игрок смотрит на полосу, а не на растущий лес.
    pub fn env_complete(&self) -> bool {
        self.pending == Some(0)
    }

    /// Готовность окружения для полосы загрузки: `(выставлено, всего)`.
    ///
    /// «Всего» считается как выставленные плюс ждущие, а не как длина списка
    /// узлов: часть объектов не рисуется вовсе (модель не загрузилась, у вида
    /// нет `.prop`), и по длине списка проценты не дошли бы до ста.
    pub fn progress(&self) -> (i64, i64) {
        let (nodes, decor) = self.placed();
        let done = (nodes + decor) as i64;
        (done, done + self.pending.unwrap_or(0) as i64)
    }

    /// Сколько сущностей окружения стоит на карте: узлов и декора. Число
    /// нужно глазами — по нему видно, доехали ли деревья с травой до сцены.
    pub fn placed(&self) -> (usize, usize) {
        (
            self.ents.iter().flatten().count(),
            self.decor_ents.iter().flatten().count(),
        )
    }
}

/// Заказ на разбор модели окружения.
struct EnvRequest {
    job: EnvJob,
    sid: String,
    variant: usize,
    dir: std::path::PathBuf,
    scale_override: Option<[f32; 3]>,
    /// Сезон карты на момент заказа ([`EnvRes::winter`]): задача уезжает в
    /// другой поток и до ресурса кадра оттуда не дотянется.
    winter: bool,
}

/// Бюджет ВРЕМЕНИ на рождение сущностей окружения за кадр.
///
/// Считать рождения штуками бесполезно: замер N-P2 показал, что цена не в
/// спавне, а в первой загрузке модели вида и варианта (~65 мс на модель, а у
/// залежи штамп из 7…15 объектов — до секунды), и двадцать рождений за кадр
/// давали кадры по 400–1300 мс. Бюджет по часам ограничивает вклад в кадр
/// честно: сколько успелось — столько и родилось, остальное следующим кадром.
const SPAWN_BUDGET_MS: u64 = 4;

/// Бюджет того же обхода, ПОКА ИДЁТ ЗАГРУЗКА партии (экран загрузки на
/// экране). Кадр в это время ничего не показывает, кроме статичной картинки,
/// поэтому беречь его незачем: чем больше успеет обход, тем короче ожидание.
///
/// Ровно так делает оригинал — он строит мир целиком под полосой загрузки и
/// не отдаёт управление, пока не поставлен последний объект
/// (`dogenerate.inc:1284-1288`, `ApplicationProcessMessages` между этапами
/// нужен только чтобы окно перерисовалось). 50 мс на кадр — это те же
/// перерисовки полосы ~20 раз в секунду.
const SPAWN_BUDGET_LOADING_MS: u64 = 50;

/// Сколько моделей окружения разбирается вне потока кадра ОДНОВРЕМЕННО.
///
/// Ограничение нужно не ради памяти, а ради кадра: на старте партии сразу
/// требуются десятки разных моделей, и если пустить их все, рабочие потоки
/// займут машину целиком — замер 2026-08-26 давал в этом окне одиночные
/// итерации обхода по 130 мс при нулевой собственной работе.
const ENV_MAX_JOBS: usize = 2;

/// Сколько моделей разбирается одновременно, ПОКА ИДЁТ ЗАГРУЗКА. Довод против
/// (кадр отдаёт машину рабочим потокам) в это время не действует: кадра, в
/// который было бы жалко, ещё нет — есть экран загрузки.
const ENV_MAX_JOBS_LOADING: usize = 8;

/// Синхронизация сцены с узлами окружения: постановка меша, туман, снятие.
#[allow(clippy::too_many_arguments)] // рендер-системе нужны все эти ресурсы
pub fn sync_env_nodes(
    mut commands: Commands,
    game_dir: Res<GameDirRes>,
    game: Res<Game>,
    net: Res<crate::game::NetRes>,
    fow: Res<FowRes>,
    relief: Res<crate::scene::ReliefRes>,
    mut res: ResMut<EnvRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<FoggedMaterial>>,
    mut images: ResMut<Assets<Image>>,
    veil: Res<FogVeilRes>,
    mut vis: Query<&mut Visibility, With<EnvEnt>>,
    loading: Res<crate::loading::LoadingRes>,
) {
    // Матрицу читаем только при создании сущности, из того же снимка, что
    // Game::nodes. Не копируем 9 чисел в каждый NodeView на каждом тике.
    let Some(world) = net.world() else { return };
    // Пелена тумана в материалы, которые родятся в этом кадре
    // (`docs/spec/fog-of-war.md` §6.2).
    let veil = veil.veil();
    // Сезон карты — из зеркала мира: он не меняется по игре, но и приезжает
    // не в первом кадре (до прихода карты `Game::winter` = лето). Ставим его
    // ДО любой печки диффузок этого кадра.
    res.winter = game.winter;
    let n = game.nodes.len();
    if res.ents.len() < n {
        res.ents.resize_with(n, || None);
    }
    let dir = game_dir.0.as_deref();
    // Пока на экране полоса загрузки, обход берёт кадр целиком и разбирает
    // модели во столько потоков, во сколько может: беречь кадр не для кого
    // (см. [`SPAWN_BUDGET_LOADING_MS`]).
    let (budget, max_jobs) = if loading.shown {
        (SPAWN_BUDGET_LOADING_MS, ENV_MAX_JOBS_LOADING)
    } else {
        (SPAWN_BUDGET_MS, ENV_MAX_JOBS)
    };

    // Разобранное вне кадра — в кадр: только `Assets::add`, всё дорогое уже
    // сделано (см. `parse_env_model`).
    {
        let _s = crate::perfprobe::span("  env: заливка моделей");
        let mut done: Vec<(EnvJob, Option<BuiltEnv>)> = Vec::new();
        res.jobs
            .retain_mut(|(job, t)| match block_on(poll_once(&mut *t)) {
                Some(built) => {
                    done.push((job.clone(), built));
                    false
                }
                None => true,
            });
        for (job, built) in done {
            let assets = built
                .map(|b| install_env_model(b, &mut meshes, &mut materials, &mut images, &veil));
            let slot = ModelSlot::Ready(assets);
            match job {
                EnvJob::Node(sid, variant) => {
                    res.models.insert((sid, variant), slot);
                }
                EnvJob::Stump(ind) => {
                    res.stump_models.insert(ind, slot);
                }
                EnvJob::Stamp(sid, variant) => {
                    res.stamp_models.insert((sid, variant), slot);
                }
            }
        }
        pump_env_jobs(&mut res, max_jobs);
    }

    // Бюджет СОЗДАНИЯ сущностей на кадр. Обновление уже созданных (видимость,
    // фаза поля) бюджета не тратит и идёт как прежде — дорого только рождение.
    //
    // Без бюджета первый кадр партии рождал все узлы карты разом: замер N-P2
    // дал 8.2 с в одном кадре (`perf-plan.md` §10.3). Это тот же приём, каким
    // оригинал разряжает работу по тикам (`secmax`, §6.3): что не влезло —
    // родится следующим кадром, а игрок видит камеру своего города, где узлы
    // появляются первыми (обход идёт по индексу узла, порядок стабилен).
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(budget);
    let _sweep = crate::perfprobe::span("  env: обход узлов");
    // Счётчики обхода: спайк в этом отрезке надо уметь объяснить, не гадая.
    let (t_sweep, mut swept, mut died_n, mut vis_n, mut born) =
        (std::time::Instant::now(), 0u32, 0u32, 0u32, 0u32);
    // Сколько объектов ждут рождения по ВРЕМЕННОЙ причине (справочники,
    // разбор модели, бюджет кадра). Ноль — окружение выставлено целиком, и
    // экран загрузки может гаснуть ([`EnvRes::env_complete`]).
    let mut pending = 0u32;

    for i in 0..res.ents.len() {
        swept += 1;
        let node = game.nodes.get(i).filter(|nd| nd.alive);
        // Узел рисуется, если у его вида есть объект окружения.
        let live = node.and_then(|nd| env_sid(nd.kind, nd.art).map(|_| nd));
        // Слот опустел, занят другим узлом ИЛИ дерево стало пнём — снести
        // сущность (пень — другой меш и другой материал, поэтому не правка на
        // месте, а пересоздание; событие разовое, на кадр их единицы).
        let died = res.ents[i].as_ref().is_some_and(|slot| {
            live.is_none_or(|nd| {
                nd.id.generation != slot.generation
                    || nd.kind != slot.kind
                    || nd.stump != slot.stump
            })
        });
        if died {
            let slot = res.ents[i].take().expect("died проверил Some");
            died_n += 1;
            commands.entity(slot.entity).despawn();
        }
        let Some(nd) = live else {
            continue;
        };
        let Some(sid) = env_sid(nd.kind, nd.art) else {
            continue;
        };

        // Туман узел НЕ ПРЯЧЕТ у границы: его гасит пелена на самом
        // материале ([`crate::render::FogVeil`]). Снимаем только то, что
        // глубоко в темноте и всё равно чёрно (см. [`env_vis`]).
        // Пока сущности нет, отступ берётся ПОТОЛКОМ: объект рождается
        // заранее и к своему появлению на свету уже стои́т на сцене. Живой
        // слот знает досягаемость своей модели и прячется по ней.
        let reach = res.ents[i].as_ref().map_or(HIDE_MARGIN_TILES, |s| s.reach);
        let state = env_vis(&fow, nd.x, nd.y, reach);
        let want = fog_visibility(state);

        // Клетка поля: корень + патч пшеницы + декаль, материал по фазе.
        if nd.kind == RES_FOOD {
            let Some(f) = nd.field else {
                continue; // узел еды без состояния поля — рисовать нечего
            };
            let mat = field::material(&f, nd.hits);
            // Слот копируется целиком: дальше нужен `&mut res` под кэш
            // материалов, а ссылка внутрь `res.ents` его бы заперла.
            let cur = res.ents[i].as_ref().map(|s| (s.entity, s.vis, s.patch));
            match cur {
                Some((entity, vis_was, patch_was)) => {
                    if vis_was != state {
                        vis_n += 1;
                        if let Ok(mut v) = vis.get_mut(entity) {
                            *v = want;
                        }
                    }
                    // Смена стадии — переставляем ТОЛЬКО материал патча.
                    let mut patch = patch_was;
                    if let Some((p, was)) = patch_was {
                        if was != mat {
                            if let Some(h) = field_material(
                                &mut res,
                                mat,
                                dir,
                                &mut materials,
                                &mut images,
                                &veil,
                            ) {
                                commands.entity(p).insert(MeshMaterial3d(h));
                                patch = Some((p, mat));
                            }
                        }
                    }
                    if vis_was != state || patch != patch_was {
                        res.ents[i] = Some(EnvSlot {
                            generation: nd.id.generation,
                            entity,
                            vis: state,
                            kind: nd.kind,
                            stump: nd.stump,
                            patch,
                            reach,
                        });
                    }
                }
                None => {
                    if std::time::Instant::now() >= deadline {
                        pending += 1;
                        continue;
                    }
                    crate::perfprobe::charge_env_spawn();
                    born += 1;
                    let _s = crate::perfprobe::span("  env: поле");
                    if let Some((root, patch)) = spawn_field(
                        &mut commands,
                        &mut res,
                        nd,
                        mat,
                        dir,
                        want,
                        relief.y(nd.x, nd.y),
                        &mut meshes,
                        &mut materials,
                        &mut images,
                        &veil,
                    ) {
                        res.ents[i] = Some(EnvSlot {
                            generation: nd.id.generation,
                            entity: root,
                            vis: state,
                            kind: nd.kind,
                            stump: nd.stump,
                            patch: Some((patch, mat)),
                            // Поле и залежь — единицы на карту, считать им
                            // досягаемость по мешу незачем: держим по потолку.
                            reach: HIDE_MARGIN_TILES,
                        });
                    }
                }
            }
            continue;
        }

        // Залежь — штамп из 7…15 объектов, а не один меш (§3.1).
        if is_deposit(nd.kind) {
            match &res.ents[i] {
                Some(slot) => {
                    if slot.vis != state {
                        vis_n += 1;
                        if let Ok(mut v) = vis.get_mut(slot.entity) {
                            *v = want;
                        }
                        res.ents[i] = Some(EnvSlot {
                            generation: nd.id.generation,
                            entity: slot.entity,
                            vis: state,
                            kind: nd.kind,
                            stump: nd.stump,
                            patch: None,
                            reach: slot.reach,
                        });
                    }
                }
                None => {
                    // Справочники окружения считает задача земли, вне потока
                    // кадра (N-P20). Пока их нет, узел ждёт кадра: поход в
                    // `importer` из кадра встаёт на мьютексе индекса файлов —
                    // это и был спайк «env: штамп залежи» в 138…339 мс.
                    if !res.env_ready() {
                        pending += 1;
                        continue;
                    }
                    if std::time::Instant::now() >= deadline {
                        pending += 1;
                        continue;
                    }
                    let _s = crate::perfprobe::span("  env: штамп залежи");
                    // Штамп ставится ЦЕЛИКОМ или никак: пока хоть одна его
                    // модель разбирается, узел ждёт следующего кадра.
                    let Some(entity) = spawn_stamp(
                        &mut commands,
                        &mut res,
                        nd,
                        sid,
                        dir,
                        want,
                        relief.y(nd.x, nd.y),
                    ) else {
                        // Штамп ставится целиком: пока хоть одна его модель
                        // разбирается, узел ждёт следующего кадра.
                        pending += 1;
                        continue;
                    };
                    crate::perfprobe::charge_env_spawn();
                    born += 1;
                    born += 1;
                    res.ents[i] = Some(EnvSlot {
                        generation: nd.id.generation,
                        entity,
                        vis: state,
                        kind: nd.kind,
                        stump: nd.stump,
                        patch: None,
                        reach: HIDE_MARGIN_TILES,
                    });
                }
            }
            continue;
        }

        // Дерево, камень, пень. Профиль вида, вариант меша, разброс размера
        // и трансформ считаются ТОЛЬКО при рождении сущности: у живого узла
        // от кадра к кадру меняется одна видимость, а обход идёт по ВСЕМ
        // узлам карты (их тысячи). Прежде эти шесть строк исполнялись на
        // каждый узел каждый кадр и стоили 1.8 мс кадра — четверть его.
        match &res.ents[i] {
            Some(slot) => {
                if slot.vis != state {
                    vis_n += 1;
                    if let Ok(mut v) = vis.get_mut(slot.entity) {
                        *v = want;
                    }
                    res.ents[i] = Some(EnvSlot {
                        generation: nd.id.generation,
                        entity: slot.entity,
                        vis: state,
                        kind: nd.kind,
                        stump: nd.stump,
                        patch: None,
                        reach: slot.reach,
                    });
                }
            }
            None => {
                // Те же ворота, что у залежи: профиль вида кадр у `importer`
                // не спрашивает — он приезжает из задачи ([`EnvWarm`]).
                if !res.env_ready() {
                    pending += 1;
                    continue;
                }
                // Профиль вида: число вариантов + масштаб — из `.prop` один раз.
                let info = kind_info(&mut res, sid, dir);
                let h = env_hash(nd.x, nd.y);
                // Пень: тот же объект переключается на меш `pinestump<ind>` и
                // материал `pinestump`, МАСШТАБ НАСЛЕДУЕТСЯ от дерева
                // (`ontagstates.inc:50-78`, спека `wood-stone-gathering.md`
                // §6.5) — поэтому бейк идёт в `DefaultScale` СОСНЫ, а не в
                // собственные 0.91 пня.
                let ind = stump_ind(stump_roll(h));
                let assets = if nd.stump {
                    stump_model(&mut res, ind, info.scale.xyz, dir)
                } else {
                    let variant = (h as usize) % info.variants.max(1);
                    env_model(&mut res, sid, variant, dir)
                };
                // `Wait` — модель ещё разбирают, вернёмся следующим кадром;
                // `Ready(None)` — не загрузилась, узел не рисуется вовсе и
                // ждать его бессмысленно: экран загрузки иначе не погаснет.
                let assets = match assets {
                    Lookup::Ready(Some(a)) => a,
                    Lookup::Wait => {
                        pending += 1;
                        continue;
                    }
                    Lookup::Ready(None) => continue,
                };
                if std::time::Instant::now() >= deadline {
                    pending += 1;
                    continue;
                }
                // Объект сидит НА земле: `AutoOffset = True` +
                // `OffsetCollideOption = ocoTerrain` (`ref/refenv.prop:293-294`),
                // движок сажает его на рельеф лучом вниз. Наклона по склону
                // нет (`refmountain.prop:235-243`) — только подъём.
                let mut tf = stamp::place(
                    Vec3::new(nd.x, relief.y(nd.x, nd.y), nd.y),
                    nd.art,
                    &info.scale,
                    h,
                    world.node(nd.id).and_then(|node| node.matrix),
                );
                if nd.stump {
                    tf.scale *= stump_scale_factor(ind, h);
                }
                crate::perfprobe::charge_env_spawn();
                born += 1;
                let box_ = pick_box(&mut res, sid);
                let entity = commands
                    .spawn((
                        GameEnt,
                        EnvEnt,
                        EnvNodeRef(nd.id),
                        EnvPickBox(box_),
                        Mesh3d(assets.mesh.clone()),
                        MeshMaterial3d(assets.material.clone()),
                        tf,
                        want,
                    ))
                    .id();
                if !crate::perfprobe::env_shadows() {
                    commands.entity(entity).insert(NotShadowCaster);
                }
                res.ents[i] = Some(EnvSlot {
                    generation: nd.id.generation,
                    entity,
                    vis: state,
                    kind: nd.kind,
                    stump: nd.stump,
                    patch: None,
                    reach: assets.reach * tf.scale.abs().max_element(),
                });
            }
        }
    }
    // Декор земли — тем же остатком кадрового бюджета, что и узлы: он
    // важнее пустой земли, но не важнее деревьев, за которыми ходят.
    let (decor_born, decor_pending) = sync_decor(
        &mut commands,
        &game,
        world,
        &fow,
        &relief,
        &mut res,
        dir,
        deadline,
        &mut vis,
    );
    born += decor_born;
    res.pending = Some(pending + decor_pending);
    pump_env_jobs(&mut res, max_jobs);
    let sweep_ms = t_sweep.elapsed().as_secs_f32() * 1000.0;
    if crate::perfprobe::on() && sweep_ms > 30.0 {
        info!(
            "env: обход {sweep_ms:.1} мс — узлов {swept}, снято {died_n}, смен видимости {vis_n}, рождено {born}"
        );
    }
}

/// Декор земли в сцену: трава, кусты, папоротник из тех же штампов, что лес
/// и камни (`docs/spec/ground-decor.md`, баг владельца 15).
///
/// Устроен проще узла ровно потому, что проще сам предмет: список приезжает
/// из мира готовым и за партию НЕ МЕНЯЕТСЯ (`sim::decor`) — значит сущность
/// рождается один раз и дальше у неё меняется только видимость по туману.
/// Ни смерти, ни пня, ни поколения слота, ни цели курсора ([`EnvNodeRef`] на
/// траву не ставится: за куст в оригинале ресурс не берётся).
///
/// Матрицу берём из `world.decor` по индексу. Для поворота и размера
/// [`env_hash`] нужен только без матрицы и для поправки выбросов масштаба.
///
/// Возвращает пару «родилось» и «сколько ещё ждут рождения»: по второму числу
/// экран загрузки понимает, что трава выставлена целиком
/// ([`EnvRes::env_complete`]).
#[allow(clippy::too_many_arguments)] // обход декора несёт ресурсы кадра
fn sync_decor(
    commands: &mut Commands,
    game: &Game,
    world: &sim::World,
    fow: &FowRes,
    relief: &crate::scene::ReliefRes,
    res: &mut EnvRes,
    dir: Option<&std::path::Path>,
    deadline: std::time::Instant,
    vis: &mut Query<&mut Visibility, With<EnvEnt>>,
) -> (u32, u32) {
    if game.decor.is_empty() {
        return (0, 0);
    }
    let _s = crate::perfprobe::span("  env: декор земли");
    if res.decor_ents.len() < game.decor.len() {
        res.decor_ents.resize_with(game.decor.len(), || None);
    }
    let (mut born, mut pending) = (0, 0);
    for (i, d) in game.decor.iter().enumerate() {
        let Some(sid) = data::patterns::art_prop(d.art) else {
            continue;
        };
        let reach = res.decor_ents[i].map_or(HIDE_MARGIN_TILES, |s| s.reach);
        let state = env_vis(fow, d.x, d.y, reach);
        let want = fog_visibility(state);
        match res.decor_ents[i] {
            Some(slot) => {
                if slot.vis != state {
                    if let Ok(mut v) = vis.get_mut(slot.entity) {
                        *v = want;
                    }
                    res.decor_ents[i] = Some(DecorSlot { vis: state, ..slot });
                }
            }
            None => {
                // Те же ворота, что у узла: справочники приезжают из задачи
                // земли, кадр к `importer` не ходит ([`EnvWarm`]).
                if !res.env_ready() {
                    // Ждут все, до кого обход не дошёл: их ровно столько,
                    // сколько осталось в списке.
                    return (born, pending + (game.decor.len() - i) as u32);
                }
                let info = kind_info(res, sid, dir);
                let h = env_hash(d.x, d.y);
                let variant = (h as usize) % info.variants.max(1);
                let assets = match env_model(res, sid, variant, dir) {
                    Lookup::Ready(Some(a)) => a,
                    Lookup::Wait => {
                        pending += 1;
                        continue;
                    }
                    // Модель не загрузилась — ждать нечего, иначе экран
                    // загрузки не погаснет никогда.
                    Lookup::Ready(None) => continue,
                };
                if std::time::Instant::now() >= deadline {
                    return (born, pending + (game.decor.len() - i) as u32);
                }
                // Декор и горные меши садятся на рельеф той же парой ключей
                // шаблона, что и деревья (`ref/refenv.prop:293-294`,
                // `ref/refmountain.prop:264-265`).
                let tf = stamp::place(
                    Vec3::new(d.x, relief.y(d.x, d.y), d.y),
                    d.art,
                    &info.scale,
                    h,
                    world.decor.get(i).and_then(|decor| decor.matrix),
                );
                crate::perfprobe::charge_env_spawn();
                born += 1;
                let entity = commands
                    .spawn((
                        GameEnt,
                        EnvEnt,
                        Mesh3d(assets.mesh.clone()),
                        MeshMaterial3d(assets.material.clone()),
                        tf,
                        want,
                    ))
                    .id();
                if !crate::perfprobe::env_shadows() {
                    commands.entity(entity).insert(NotShadowCaster);
                }
                res.decor_ents[i] = Some(DecorSlot {
                    entity,
                    vis: state,
                    reach: assets.reach * tf.scale.abs().max_element(),
                });
            }
        }
    }
    (born, pending)
}

/// Шаг выборки профиля чаши по радиусу, МОДЕЛЬНЫЕ единицы.
const PIT_STEP: f32 = 0.25;

/// Окно, в котором для радиуса берётся САМАЯ НИЗКАЯ вершина воронки. Профиль
/// обязан быть нижней огибающей чаши, а не её средней линией: чаша не тело
/// вращения (на радиусе 2.5…5 её вершины разбросаны от −1.55 до +0.24), и
/// стоит земле оказаться выше хоть одной вершины — плоский четырёхугольник
/// клетки вылезает наружу зелёным пятном ПОСРЕДИ воронки. Ровно это и было
/// видно на `_p7.dep.ours.png`: профиль считался по СРЕДНЕЙ высоте (−0.83 там,
/// где дно на −1.55), и трава пробивала укладку валунов.
const PIT_WINDOW: f32 = 0.5;

/// Запас продавливания сверх самой низкой вершины, модельные единицы.
const PIT_MARGIN: f32 = 0.15;

/// Воронка залежи в мире: центр (тайлы) и её масштаб из паттерна.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DepositPit {
    pub center: Vec2,
    pub scale: f32,
}

/// Ямы под воронками всех залежей карты плюс общий профиль чаши — вход для
/// локального продавливания меша земли ([`crate::scene::ground_mesh`]).
///
/// Почему продавливаем: решение владельца «Рельеф-1» запрещает КОПАТЬ рельеф
/// (в оригинале поле высот паттернов залежей нулевое), но разрешает локальное
/// КЛИЕНТСКОЕ продавливание меша земли, если чаша иначе не читается. Она не
/// читается совсем: замер по `minegold.osm` (зонд П7b) — 69 % видимой сверху
/// площади воронки лежит НИЖЕ нуля, и сплошная плоскость земли срезает всю
/// каменную укладку, оставляя один травяной ободок с трещинами. Сим и
/// проходимость не трогаются: это вершины меша земли и ничего больше.
#[derive(Default)]
pub struct DepositPits {
    pits: Vec<DepositPit>,
    /// `depth[i]` — насколько (модельные единицы) опустить землю на радиусе
    /// `i · PIT_STEP` от центра воронки. Нижняя огибающая чаши + запас.
    depth: Vec<f32>,
}

impl DepositPits {
    /// На сколько тайлов опустить землю в точке `(x, y)`.
    pub fn dip(&self, x: f32, y: f32) -> f32 {
        let p = Vec2::new(x, y);
        let mut out = 0.0f32;
        for pit in &self.pits {
            let r = (p - pit.center).length() / pit.scale;
            out = out.max(self.depth_at(r) * pit.scale);
        }
        out
    }

    /// Есть ли рядом с клеткой яма — тогда клетку дробим.
    pub fn near(&self, x: f32, y: f32, slack: f32) -> bool {
        let p = Vec2::new(x, y);
        let r = self.depth.len() as f32 * PIT_STEP;
        self.pits
            .iter()
            .any(|pit| (p - pit.center).length() < r * pit.scale + slack)
    }

    /// Глубина по радиусу (модельные единицы), линейно между выборками.
    fn depth_at(&self, r: f32) -> f32 {
        if self.depth.is_empty() {
            return 0.0;
        }
        let t = r / PIT_STEP;
        let i = t.floor().max(0.0) as usize;
        let get = |i: usize| self.depth.get(i).copied().unwrap_or(0.0);
        if i + 1 >= self.depth.len() {
            return get(i);
        }
        let f = t - i as f32;
        get(i) + (get(i + 1) - get(i)) * f
    }
}

/// Нижняя огибающая чаши по вершинам `minegold.osm` (тот же меш у железа и
/// угля, `nature-deposits.md` §3.2). Без копии игры — замеренная таблица.
fn funnel_depth_profile(dir: Option<&std::path::Path>) -> Vec<f32> {
    let verts = dir
        .and_then(|d| importer::load_env(d, "minegold", 0).ok())
        .and_then(|m| m.frames.into_iter().next());
    let Some(verts) = verts else {
        // Замер зонда по бандам 0.5: до 5.0 дно −1.55, на 5.5 уже −0.50,
        // с 6.0 чаша выше нуля.
        return sample_profile(&[(0.0, 1.70), (5.0, 1.70), (5.5, 0.65), (6.0, 0.0)]);
    };
    let rmax = verts
        .iter()
        .map(|v| (v[0] * v[0] + v[1] * v[1]).sqrt())
        .fold(0.0f32, f32::max);
    let n = (rmax / PIT_STEP).ceil() as usize + 1;
    let mut depth = vec![0.0f32; n];
    for (i, d) in depth.iter_mut().enumerate() {
        let r = i as f32 * PIT_STEP;
        let mut low = 0.0f32;
        for v in &verts {
            let vr = (v[0] * v[0] + v[1] * v[1]).sqrt();
            if (vr - r).abs() <= PIT_WINDOW {
                low = low.min(v[2]);
            }
        }
        *d = if low < 0.0 { -low + PIT_MARGIN } else { 0.0 };
    }
    // Хвост из нулей не нужен: он только раздувает радиус дробления клеток.
    while depth.last() == Some(&0.0) {
        depth.pop();
    }
    depth
}

/// Таблица (радиус, глубина) → выборки с шагом [`PIT_STEP`].
fn sample_profile(table: &[(f32, f32)]) -> Vec<f32> {
    let rmax = table.last().map(|t| t.0).unwrap_or(0.0);
    let n = (rmax / PIT_STEP).ceil() as usize + 1;
    (0..n)
        .map(|i| {
            let r = i as f32 * PIT_STEP;
            let mut out = table.first().map(|t| t.1).unwrap_or(0.0);
            for w in table.windows(2) {
                let ((r0, d0), (r1, d1)) = (w[0], w[1]);
                if r >= r0 && r <= r1 {
                    out = d0 + (d1 - d0) * (r - r0) / (r1 - r0).max(1e-6);
                }
            }
            if r > rmax {
                out = 0.0;
            }
            out
        })
        .collect()
}

/// Пятнадцать штампов залежей из `pattern.lib` — ЕДИНСТВЕННОЕ место, где они
/// разбираются, и зовётся оно только из потока задачи (кирпич N-P20).
///
/// Почему единственное. Разбор — это 30 МБ `pattern.lib`, и у него есть свой
/// файловый кэш (`importer::pattern`, bincode в `asset-cache`). Пока вызовы
/// шли ПОСЛЕДОВАТЕЛЬНО (сначала земля в кадре, потом первый штамп), второй
/// вызов брал готовое и стоил единицы миллисекунд. Стоило унести землю в
/// задачу — вызовы стали ОДНОВРЕМЕННЫМИ: оба разбирали библиотеку с нуля и оба
/// писали один файл кэша, и цена штампа в кадре выросла 5.4 → 138…339 мс
/// (замер круга 1 N-P20). Поэтому разбор ровно один, а его результат
/// раздаётся обоим потребителям: яме под воронкой ([`deposit_pits`]) и
/// составу штампа ([`EnvRes::set_patterns`]).
pub fn load_patterns(dir: Option<&std::path::Path>) -> Vec<importer::pattern::Pattern> {
    dir.map(importer::pattern::load_mine_patterns)
        .transpose()
        .map_err(|e| warn!("таблицы паттернов не прочитались ({e:#}) — залежь одной воронкой"))
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// Посчитать справочники окружения для карты — зовётся ТОЛЬКО из потока
/// задачи ([`crate::scene::bake_field`]). Разбор и обходы папки игры здесь
/// стоят столько, сколько стоят: кадр их не ждёт.
pub fn warm_env(
    nodes: &[(u8, u16, f32, f32)],
    decor_arts: &[u16],
    dir: &std::path::Path,
) -> EnvWarm {
    let patterns = load_patterns(Some(dir));
    // Профиль — по ПОРОДАМ, которые есть на карте: у одного «дерева» их до
    // сорока семи, и у каждой свой `.prop` с числом вариантов меша и вилкой
    // разброса размера.
    let mut kinds: Vec<(&'static str, KindInfo)> = Vec::new();
    for (kind, art, _, _) in nodes {
        let Some(sid) = env_sid(*kind, *art) else {
            continue;
        };
        if kinds.iter().any(|(s, _)| *s == sid) {
            continue;
        }
        kinds.push((
            sid,
            KindInfo {
                variants: importer::env_mesh_variants(dir, sid).max(1),
                scale: importer::default_scale(dir, importer::RACE_ENV, sid),
            },
        ));
    }
    // Декор земли: породы те же `.prop` в `data/objects/env`, и профиль им
    // нужен тот же — число вариантов меша и вилка разброса размера. Пород у
    // травы под три десятка, поэтому список приходит уже без повторов.
    for art in decor_arts {
        let Some(sid) = data::patterns::art_prop(*art) else {
            continue;
        };
        if kinds.iter().any(|(s, _)| *s == sid) {
            continue;
        }
        kinds.push((
            sid,
            KindInfo {
                variants: importer::env_mesh_variants(dir, sid).max(1),
                scale: importer::default_scale(dir, importer::RACE_ENV, sid),
            },
        ));
    }
    // Число вариантов меша у объектов штампов — по всем прочитанным штампам:
    // какой из пяти выпадет узлу, решает его хэш, и гадать дешевле, чем
    // оставить кадру хоть один поход в `importer`.
    let mut stamp_variants: Vec<(String, usize)> = Vec::new();
    if nodes.iter().any(|(k, _, _, _)| is_deposit(*k)) {
        for p in &patterns {
            for o in &p.objects {
                if stamp_variants.iter().any(|(s, _)| *s == o.sid) {
                    continue;
                }
                let n = importer::env_mesh_variants(dir, &o.sid).max(1);
                stamp_variants.push((o.sid.clone(), n));
            }
        }
    }
    EnvWarm {
        patterns,
        stamp_variants,
        kinds,
    }
}

/// Ямы под всеми залежами карты. `pats` — разбор [`load_patterns`]; `dir`
/// нужен профилю чаши (`minegold.osm`), а не штампам.
pub fn deposit_pits<'a>(
    nodes: impl Iterator<Item = (u8, u16, f32, f32)> + 'a,
    pats: &[importer::pattern::Pattern],
    dir: Option<&std::path::Path>,
) -> DepositPits {
    let mut pits = Vec::new();
    for (kind, art, x, y) in nodes {
        if !is_deposit(kind) {
            continue;
        }
        let Some(sid) = env_sid(kind, art) else {
            continue;
        };
        let names = importer::pattern::mine_patterns_of(sid);
        // Штамп берётся из узла (его выбрал генератор); хэш — запасной путь.
        let pick = data::patterns::mine_stamp_name(art)
            .unwrap_or_else(|| names[(env_hash(x, y) >> 8) as usize % names.len()]);
        match pats
            .iter()
            .find(|p| p.name == pick)
            .and_then(|p| p.funnel())
        {
            Some(f) => pits.push(DepositPit {
                center: Vec2::new(x + f.pos[0], y + f.pos[2]),
                scale: f.scale,
            }),
            None => pits.push(DepositPit {
                center: Vec2::new(x, y),
                scale: 0.3152,
            }),
        }
    }
    let depth = if pits.is_empty() {
        Vec::new()
    } else {
        funnel_depth_profile(dir)
    };
    DepositPits { pits, depth }
}

/// Постановка залежи штампом: корень без меша (носитель тумана) + по ребёнку
/// на объект паттерна. Возвращает сущность корня.
#[allow(clippy::too_many_arguments)] // ассеты Bevy передаются по одному
fn spawn_stamp(
    commands: &mut Commands,
    res: &mut EnvRes,
    nd: &client::logic::NodeView,
    sid: &str,
    dir: Option<&std::path::Path>,
    want: Visibility,
    // Высота земли под узлом, тайлы ([`crate::scene::ReliefRes`]).
    ground_y: f32,
) -> Option<Entity> {
    // Сначала СОБРАТЬ все модели штампа и только потом ставить сущности:
    // корень создаётся один раз, и объект, чья модель ещё разбирается, иначе
    // остался бы без меша навсегда.
    let objects = {
        let _s = crate::perfprobe::span("  env: состав штампа");
        stamp_objects(res, nd, sid, dir)
    };
    let mut ready: Vec<(importer::pattern::PatternObject, EnvAssets)> =
        Vec::with_capacity(objects.len());
    for o in objects {
        // Вариант меша (`RandomMeshName`) — чистая функция МИРОВЫХ координат
        // объекта штампа: одинакова на всех узлах клиента.
        let (wx, wz) = (nd.x + o.pos[0], nd.y + o.pos[2]);
        let variants = stamp_variants(res, &o.sid, dir);
        let variant = (env_hash(wx, wz) as usize) % variants.max(1);
        match stamp_model(res, &o.sid, variant, dir) {
            Lookup::Wait => return None,
            Lookup::Ready(Some(a)) => ready.push((o, a)),
            // Модель не загрузилась — объект штампа просто не рисуется.
            Lookup::Ready(None) => {}
        }
    }
    let root = commands
        .spawn((
            GameEnt,
            EnvEnt,
            Transform::from_xyz(nd.x, ground_y, nd.y),
            want,
            InheritedVisibility::default(),
        ))
        .id();
    for (o, assets) in ready {
        // Направление объекта = (Up.X, Up.Z) паттерна; в базис клиента его
        // переводит та же связка, что у зданий.
        let (dx, dy) = (o.yaw.cos(), o.yaw.sin());
        let yaw = client::logic::yaw_from_dir(dx, dy) + ENV_YAW_OFFSET;
        let box_ = pick_box(res, &o.sid);
        let part = commands
            .spawn((
                GameEnt,
                EnvPartEnt,
                // Цель курсора — сама воронка: кусты вокруг неё декор, за них в
                // оригинале ресурс не берётся.
                EnvNodeRef(nd.id),
                EnvPickBox(box_),
                Mesh3d(assets.mesh.clone()),
                MeshMaterial3d(assets.material.clone()),
                Transform::from_xyz(o.pos[0], o.pos[1], o.pos[2])
                    .with_rotation(Quat::from_rotation_y(yaw))
                    .with_scale(Vec3::splat(o.scale)),
                Visibility::Inherited,
                ChildOf(root),
            ))
            .id();
        if !crate::perfprobe::env_shadows() {
            commands.entity(part).insert(NotShadowCaster);
        }
    }
    Some(root)
}

/// Состав штампа для узла: объекты поставленного паттерна либо — если
/// `pattern.lib` не прочитался — одна воронка с углом и масштабом из `.prop`.
///
/// Какой из пяти штампов поставлен, знает ГЕНЕРАТОР: он выбирает его рулеткой
/// по `Freq` и гасит частоту после успеха (`dogenerate.inc:557`,
/// `misc.script:3634-3653`). Поэтому имя приезжает в узле
/// ([`data::patterns::MINE_STAMPS`]), а хэш координат остаётся лишь запасным
/// путём — для карт из синтетических штампов и старых реплеев.
///
/// Ресурсные объекты штампа (ёлочки `firsmall1` у `mnc_4`, `mni_2`, `mni_5`,
/// `mng_3`) отсюда ВЫБРАСЫВАЮТСЯ: они прошли классификацию `initial.inc:57`
/// как дерево, значит генератор завёл их отдельными узлами и рисует их общий
/// путь. Останься они здесь — выросли бы дважды.
fn stamp_objects(
    res: &mut EnvRes,
    nd: &client::logic::NodeView,
    sid: &str,
    dir: Option<&std::path::Path>,
) -> Vec<importer::pattern::PatternObject> {
    // Разбора здесь НЕТ: штампы приезжают из задачи земли готовыми
    // ([`EnvRes::set_patterns`]), а узел без них до кадра не доходит.
    let h = env_hash(nd.x, nd.y);
    let names = importer::pattern::mine_patterns_of(sid);
    let pick = data::patterns::mine_stamp_name(nd.art)
        .unwrap_or_else(|| names[(h >> 8) as usize % names.len()]);
    if let Some(p) = res
        .patterns
        .as_ref()
        .and_then(|ps| ps.iter().find(|p| p.name == pick))
    {
        return p
            .objects
            .iter()
            .filter(|o| data::patterns::art_index(&o.base) == 0)
            .cloned()
            .collect();
    }
    // Запасной путь: воронка без штампа, но всё равно БЕЗ случайности —
    // угол по ресурсу, масштаб из `.prop` (§7 п. 2).
    let scale = dir
        .map(|d| importer::pattern::env_scale(d, sid).uniform())
        .unwrap_or(1.0);
    vec![importer::pattern::PatternObject {
        race: importer::RACE_ENV.to_string(),
        base: sid.to_string(),
        sid: sid.to_string(),
        pos: [0.0; 3],
        yaw: funnel_yaw_deg(nd.kind).to_radians(),
        scale,
    }]
}

/// Число вариантов меша объекта штампа (кэш на sid).
/// Коробка пика объекта окружения из его `.prop`
/// (`CustomBoundingAABBMin/Max`, `collisionmeshproperty`).
///
/// Именно её проверяет луч мыши у оригинала
/// (`GetGameObjectRayCastAABBByHandle`, `control.script:184`), а НЕ габарит
/// меша: у шаблона `refenv.prop:83-92` это столбик 1×2.1×1 тайла вокруг
/// комля, тогда как крона сосны уходит вчетверо выше. Пик по мешу давал топор
/// над травой за деревьями и уводил приказ на дерево, которого игрок не
/// показывал.
fn pick_box(res: &mut EnvRes, sid: &str) -> client::logic::pick::HitBox {
    if let Some(b) = res.pick_boxes.get(sid) {
        return *b;
    }
    let b = client::logic::pick::env_box_for(sid);
    res.pick_boxes.insert(sid.to_string(), b);
    b
}

fn stamp_variants(res: &mut EnvRes, sid: &str, dir: Option<&std::path::Path>) -> usize {
    if let Some(n) = res.stamp_variants.get(sid) {
        return *n;
    }
    let n = dir
        .map(|d| importer::env_mesh_variants(d, sid).max(1))
        .unwrap_or(1);
    res.stamp_variants.insert(sid.to_string(), n);
    n
}

/// Ассеты объекта штампа: меш в МОДЕЛЬНЫХ единицах (масштаб паттерна
/// применяется трансформом сущности, потому что он полный, а не множитель).
fn stamp_model(
    res: &mut EnvRes,
    sid: &str,
    variant: usize,
    dir: Option<&std::path::Path>,
) -> Lookup {
    let key = (sid.to_string(), variant);
    match res.stamp_models.get(&key) {
        Some(ModelSlot::Ready(a)) => return Lookup::Ready(a.clone()),
        Some(ModelSlot::Loading) => return Lookup::Wait,
        None => {}
    }
    let Some(dir) = dir else {
        res.stamp_models.insert(key, ModelSlot::Ready(None));
        return Lookup::Ready(None);
    };
    res.stamp_models.insert(key, ModelSlot::Loading);
    request_env_model(
        res,
        EnvJob::Stamp(sid.to_string(), variant),
        sid,
        variant,
        dir,
        Some([1.0; 3]),
    );
    Lookup::Wait
}

/// Заказать разбор модели окружения вне потока кадра.
fn request_env_model(
    res: &mut EnvRes,
    job: EnvJob,
    sid: &str,
    variant: usize,
    dir: &std::path::Path,
    scale_override: Option<[f32; 3]>,
) {
    res.queue.push_back(EnvRequest {
        job,
        sid: sid.to_string(),
        variant,
        dir: dir.to_path_buf(),
        scale_override,
        winter: res.winter,
    });
}

/// Запустить заказы, пока есть свободные места среди [`ENV_MAX_JOBS`].
fn pump_env_jobs(res: &mut EnvRes, max_jobs: usize) {
    while res.jobs.len() < max_jobs {
        let Some(r) = res.queue.pop_front() else {
            return;
        };
        let (sid, dir, variant, scale) = (r.sid, r.dir, r.variant, r.scale_override);
        let winter = r.winter;
        let task = AsyncComputeTaskPool::get()
            .spawn(async move { parse_env_model(&sid, variant, &dir, scale, winter) });
        res.jobs.push((r.job, task));
    }
}

// ---- поле пшеницы -------------------------------------------------------

/// Постановка клетки поля: корень (носитель тумана) + патч пшеницы + декаль.
/// Возвращает (корень, патч) — патчу потом переставляют материал по фазе.
///
/// Порядок ровно как в оригинале: и меш, и декаль появляются в кадре создания
/// клетки, до первого тика стейт-машины (§6.6).
#[allow(clippy::too_many_arguments)] // ассеты Bevy передаются по одному
fn spawn_field(
    commands: &mut Commands,
    res: &mut EnvRes,
    nd: &client::logic::NodeView,
    mat: FieldMat,
    dir: Option<&std::path::Path>,
    want: Visibility,
    // Высота земли под клеткой, тайлы ([`crate::scene::ReliefRes`]).
    ground_y: f32,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<FoggedMaterial>,
    images: &mut Assets<Image>,
    veil: &FogVeil,
) -> Option<(Entity, Entity)> {
    let h = env_hash(nd.x, nd.y);
    // `RandomMeshName = True`, три меша `field1/2/3.osm` (`field.prop:33-38`)
    // — вариант хэшем координат, как у леса.
    let variants = kind_info(res, "field", dir).variants;
    // Куб ±0.5 тайла (`env/field.prop:16-25`) — своя коробка клетки поля.
    let field_box = pick_box(res, "field");
    let mesh = field_mesh(res, h as usize % variants.max(1), dir, meshes)?;
    let material = field_material(res, mat, dir, materials, images, veil)?;
    let root = commands
        .spawn((
            GameEnt,
            EnvEnt,
            Transform::from_xyz(nd.x, ground_y, nd.y),
            want,
            InheritedVisibility::default(),
        ))
        .id();
    let patch = commands
        .spawn((
            GameEnt,
            EnvPartEnt,
            // Цель курсора: над созревшей клеткой оригинал показывает
            // `crGainFood` (`doupdatecursor.inc:80-85`).
            EnvNodeRef(nd.id),
            EnvPickBox(field_box),
            Mesh3d(mesh),
            MeshMaterial3d(material),
            Transform::from_rotation(Quat::from_rotation_y(
                ENV_YAW_OFFSET - FIELD_ROLL_DEG.to_radians(),
            )),
            Visibility::Inherited,
            // Пшеница у оригинала рисуется вне модели освещения (`env.mat`
            // гасит Ambient и Diffuse) — тени она не принимает и, судя по
            // кадрам, не отбрасывает. ДОПУЩЕНИЕ: `Tag` у материалов поля −1,
            // и как движок сортирует тени, из данных не выводится (§7 п. 6).
            NotShadowCaster,
            ChildOf(root),
        ))
        .id();
    if let Some(d) = field_decal(res, dir, meshes, materials, images, veil) {
        commands.spawn((
            GameEnt,
            EnvPartEnt,
            Mesh3d(d.mesh),
            MeshMaterial3d(d.material),
            // Угол пятна — 45° либо 225° (§3.2); знак тот же, что у патча.
            Transform::from_rotation(Quat::from_rotation_y(
                -field::decal_angle_deg(h >> 48).to_radians(),
            )),
            Visibility::Inherited,
            NotShadowCaster,
            ChildOf(root),
        ));
    }
    Some((root, patch))
}

/// Меш варианта клетки (`field1/2/3.osm`) в масштабе `DefaultScale`.
/// Материал сюда НЕ входит: у поля он меняется по фазе, а `importer::load_env`
/// подобрал бы текстуру по имени МЕША (`field2.mesh` → материал `field2`),
/// то есть стадия роста зависела бы от варианта геометрии — чушь.
fn field_mesh(
    res: &mut EnvRes,
    variant: usize,
    dir: Option<&std::path::Path>,
    meshes: &mut Assets<Mesh>,
) -> Option<Handle<Mesh>> {
    if let Some(cached) = res.field_meshes.get(&variant) {
        return cached.clone();
    }
    let built = dir.and_then(|dir| {
        let model = importer::load_env(dir, "field", variant)
            .map_err(|e| debug!("поле, вариант {variant}: меш не загрузился ({e:#})"))
            .ok()?;
        let positions: Vec<[f32; 3]> = model
            .frames
            .first()?
            .iter()
            .map(|p| to_world(*p, model.scale.xyz))
            .collect();
        let normals = {
            let _s = crate::perfprobe::span("  env: сглаживание нормалей");
            env_normals(&positions, &model.indices)
        };
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, model.uvs.clone());
        mesh.insert_indices(Indices::U32(model.indices.clone()));
        Some(meshes.add(mesh))
    });
    res.field_meshes.insert(variant, built.clone());
    built
}

/// Показатель гамма-кривой, которой закодированы числа `.mat` и тексели
/// `.dds` оригинала (`field-growth-colorspace.md` §5.2, §6 п. 1).
pub const EMISSION_GAMMA: f32 = 2.2;

/// Эмиссия материала из `.mat` — **sRGB-число**, а не линейное: оригинал
/// считает и выводит в 8-битной гамме (буфер сцены `GL_RGBA8 = 0x8058`,
/// `cossacks.c:279580`; sRGB-констант во всех 17904 функциях корпуса нет, при
/// том что DXT-энумы тем же поиском находятся — `field-growth-colorspace.md`
/// §3). Оригинал пишет в кадр ровно `C = E * T`, обе величины гамма-кодированы.
///
/// У нас текстура загружена как sRGB, то есть сэмпл уже линейный
/// `L = srgb_to_linear(T)`, а кадр кодируется обратно. Точный эквивалент —
/// `srgb_to_linear(E * linear_to_srgb(L))`; практический, одной константой и
/// без двух преобразований в шейдере, — `L * E^2.2` (§5.2, ошибка от −3 до +2
/// байта по всему диапазону `T`). Ставить `E` линейным множителем НЕЛЬЗЯ: при
/// `T = 1` это даёт 229-й байт вместо 199-го — на 15 % ярче оригинала. Спека
/// §5.2 называет 232, но это её арифметическая описка: обратное кодирование
/// кадра даёт 228.70 точной кривой IEC 61966-2-1 (`Rgba8UnormSrgb`) и 227.93
/// чистой степенью 1/2.2 — обе ближе к 229, чем к 232, так что кривой разрыв
/// не объясняется. Похоже, в §5.2 затекло `255 · 0.909804 = 232` из строки
/// созревшего поля в таблице §4. Вывод спеки от этого не меняется.
///
/// Числа: `0.78125 → 0.580949` (`field1..7`, `env.mat:89-91`),
/// `(0.909804, 0.854902, 0.764706) → (0.812242, 0.708298, 0.554227)`
/// (созревшее `field`, `env.mat:67-69`).
pub fn emission_to_linear(e: importer::text::Rgba) -> LinearRgba {
    LinearRgba::new(
        e.r.powf(EMISSION_GAMMA),
        e.g.powf(EMISSION_GAMMA),
        e.b.powf(EMISSION_GAMMA),
        1.0,
    )
}

/// Материал стадии: текстура `field*.dds` и числа `env.mat` — ОДНИМ разбором
/// импортёра ([`importer::text::find_material`]). Своего чтения `.mat` у
/// разбора земли нет: пока копий разбора было две, наследование `refurl`
/// знала только одна.
///
/// `Ambient = 0`, `Diffuse = 0`, `Emission = 0.78125` (`env.mat:83-91`,
/// стадия `field1`; у созревшего поля эмиссия тёплая — 0.9098, 0.8549,
/// 0.7647, `env.mat:67-69`) означают ровно «`unlit`, цвет = эмиссия ×
/// текстура»: ни солнце, ни тень, ни время суток пшеницу не трогают (§6.1).
/// Смешивание и отсечение своих строк у стадий нет — оба приходят по
/// `refurl` из шаблона (`env.mat:71` → `refbase.mat:17-18`): `bmAlphaTest50`
/// (вырезка по альфе 0.5) и `fcNoCull` (обе стороны).
fn field_material(
    res: &mut EnvRes,
    mat: FieldMat,
    dir: Option<&std::path::Path>,
    materials: &mut Assets<FoggedMaterial>,
    images: &mut Assets<Image>,
    veil: &FogVeil,
) -> Option<Handle<FoggedMaterial>> {
    if let Some(cached) = res.field_mats.get(&mat) {
        return cached.clone();
    }
    // Зимняя карта берёт набор с суффиксом `w` — `field1` -> `field1w`
    // (`env/env.inc/ontagstates.inc:92-94, 121-122, 137-138`); имена держит
    // [`FieldMat::name`].
    let name = mat.name(res.winter);
    let built = dir.and_then(|dir| {
        let info = importer::text::find_material(dir, name)?;
        let texture = load_dds(info.texture.as_deref()?, images)?;
        // Альфа берётся из текстуры, а не из материала: `Emission.Alpha` в
        // фиксированном конвейере OpenGL на прозрачность не влияет
        // (`refbase.mat:97` — там единица у всех).
        let e = emission_to_linear(info.front.emission);
        let (double_sided, cull_mode) = face_culling(info.face_culling);
        Some(materials.add(FoggedMaterial {
            base: StandardMaterial {
                base_color: Color::LinearRgba(e),
                base_color_texture: Some(texture),
                unlit: true,
                double_sided,
                cull_mode,
                alpha_mode: alpha_mode(info.blending),
                ..default()
            },
            extension: veil.clone(),
        }))
    });
    res.field_mats.insert(mat, built.clone());
    built
}

/// Квад декали `envfieldd` под клеткой: сторона `60 · 0.03605085 · 1.3`
/// (`misc.script:4299-4300`), текстура из `decals.mat`, обычная прозрачность
/// (`bmTransparency`, `decals.mat:17-22`). Один набор на всю карту.
///
/// `envfieldd` — ключ декали в обоих сезонах. Имя материала меняется
/// в `data/terrain/decals/decals.lib:38–41`.
fn field_decal(
    res: &mut EnvRes,
    dir: Option<&std::path::Path>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<FoggedMaterial>,
    images: &mut Assets<Image>,
    veil: &FogVeil,
) -> Option<EnvAssets> {
    if let Some(cached) = &res.field_decal {
        return cached.clone();
    }
    let built = dir.and_then(|dir| {
        let path = importer::decal::seasonal_decal_texture(dir, "envfieldd", res.winter)?;
        let texture = load_dds(&path, images)?;
        let scale = importer::default_scale(dir, importer::RACE_ENV, "field").uniform();
        let size = FIELD_DECAL_SCALE * scale * importer::decal::TEX_SCALE_FIX;
        Some(EnvAssets {
            // Декаль плоская и тени не отбрасывает — досягаемость у неё
            // только собственная, по половине стороны квада.
            reach: size * 0.5 + FOG_RAMP_TILES,
            mesh: meshes.add(crate::buildings::decal_mesh(size)),
            material: materials.add(FoggedMaterial {
                base: StandardMaterial {
                    base_color: Color::WHITE,
                    base_color_texture: Some(texture),
                    alpha_mode: AlphaMode::Blend,
                    perceptual_roughness: 1.0,
                    metallic: 0.0,
                    reflectance: 0.0,
                    double_sided: true,
                    cull_mode: None,
                    ..default()
                },
                extension: veil.clone(),
            }),
        })
    });
    res.field_decal = Some(built.clone());
    built
}

/// `Material.BlendingMode` игры в режим Bevy: `bmOpaque` — без прозрачности,
/// `bmAlphaTest50` — вырезка по альфе 0.5, `bmTransparency` — обычное
/// смешивание, `bmAdditive` — аддитивное. Где какое значение встречается в
/// поставке, перечислено у [`importer::text::BlendingMode`].
fn alpha_mode(blending: importer::text::BlendingMode) -> AlphaMode {
    use importer::text::BlendingMode as Bm;
    match blending {
        Bm::Opaque => AlphaMode::Opaque,
        Bm::AlphaTest50 => AlphaMode::Mask(0.5),
        Bm::Transparency => AlphaMode::Blend,
        Bm::Additive => AlphaMode::Add,
    }
}

/// `Material.FaceCulling` в пару Bevy `(double_sided, cull_mode)`: `fcNoCull`
/// рисует обе стороны и на изнанке разворачивает нормаль (`refbase.mat:18` —
/// листва, декор и пшеница окружения), `fcCull` — только передние грани
/// (`refunit.mat:18`).
fn face_culling(culling: importer::text::FaceCulling) -> (bool, Option<Face>) {
    match culling {
        importer::text::FaceCulling::Cull => (false, Some(Face::Back)),
        importer::text::FaceCulling::NoCull => (true, None),
    }
}

/// Текстура игры в Bevy-картинку (DDS: DXT1/5 юнитов, окружения и декалей).
fn load_dds(path: &std::path::Path, images: &mut Assets<Image>) -> Option<Handle<Image>> {
    let bytes = std::fs::read(path)
        .map_err(|e| warn!("текстура {} не читается: {e}", path.display()))
        .ok()?;
    let image = Image::from_buffer(
        &bytes,
        ImageType::Extension("dds"),
        CompressedImageFormats::all(),
        true,
        ImageSampler::Default,
        RenderAssetUsages::RENDER_WORLD,
    )
    .map_err(|e| warn!("текстура {} не декодируется: {e}", path.display()))
    .ok()?;
    Some(images.add(image))
}

/// Компонент любого меша окружения (фильтр запроса видимости).
#[derive(Component)]
pub struct EnvEnt;

/// Объект внутри штампа залежи (воронка, куст, подорожник). Видимость
/// наследует от корня узла, поэтому в запрос тумана не входит.
#[derive(Component)]
pub struct EnvPartEnt;

/// Обратная ссылка «меш окружения → узел ресурса». Нужна пику курсора: цель
/// под мышью оригинал берёт по СПРАЙТУ объекта (`GetGameObjectUnderMouse`), а
/// не по кругу вокруг его центра на земле — у дерева крона висит над точкой,
/// далеко от неё по экрану (спека `docs/spec/input-cursors.md` §3.4).
#[derive(Component, Clone, Copy)]
pub struct EnvNodeRef(pub sim::NodeId);

/// Коробка пика объекта окружения ([`pick_box`]) — на той же сущности, что и
/// [`EnvNodeRef`]. Курсор и ПКМ проверяют луч против НЕЁ, а не против
/// `Aabb` меша.
#[derive(Component, Clone, Copy)]
pub struct EnvPickBox(pub client::logic::pick::HitBox);

/// Состояние окружения для сущности: `Unknown` — только ГЛУБОКО в темноте.
///
/// У оригинала туман перекрывает объект поверхностью и гасит его плавно
/// (`docs/spec/fog-of-war.md` §6.2), поэтому у границы объект не прячется, а
/// темнеет — этим занят материал ([`crate::render::FogVeil`]). Скачок
/// видимости на кромке круга обзора и был тем миганием, на которое жаловался
/// владелец: решётка пересчитывается раз в 0.1 с, и у идущего юнита клетки на
/// кромке переключаются туда-сюда.
fn env_vis(fow: &FowRes, x: f32, y: f32, reach: f32) -> Vis {
    let margin = match hide_mode() {
        // Рычаг замера: не снимаем вовсе — ровно поведение оригинала.
        HideMode::Off => return Vis::Visible,
        // Рычаг замера: прежний общий порог в три тайла (до кирпича N-C58).
        HideMode::Flat3 => 3.0,
        HideMode::Reach => hide_margin(reach),
    };
    if fow.deep_dark(x, y, margin) {
        Vis::Unknown
    } else {
        Vis::Visible
    }
}

/// Режим снятия объекта окружения со сцены — рычаг ЗАМЕРА `CR_ENV_HIDE`
/// (оборот 2026-08-29, «нужна ли наша оптимизация вообще»).
///
/// У оригинала снятия нет вовсе: объект под пеленой рисуется и тень
/// отбрасывает всегда (`docs/spec/fog-of-war.md` §6.2, §8). Наше снятие —
/// оптимизация, и её цена меряется сравнением прогонов подряд: пересборка
/// между ними стоит дороже самого замера.
#[derive(Clone, Copy, PartialEq, Eq)]
enum HideMode {
    /// Снимать по досягаемости меша (умолчание, `reach`).
    Reach,
    /// Не снимать никогда (`off`) — как оригинал.
    Off,
    /// Прежний общий порог в три тайла (`flat3`).
    Flat3,
}

fn hide_mode() -> HideMode {
    static MODE: std::sync::OnceLock<HideMode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| {
        match std::env::var("CR_ENV_HIDE")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "off" => HideMode::Off,
            "flat3" => HideMode::Flat3,
            _ => HideMode::Reach,
        }
    })
}

/// Скат маски тумана: около полутайла (PCF плюс билинейность, замер
/// оригинала — `docs/spec/fog-of-war.md` §5.1).
const FOG_RAMP_TILES: f32 = 0.5;

/// Досягаемость модели, тайлы: как далеко от своей точки объект способен
/// положить пиксель на экран.
///
/// Слагаемых два. Первое — собственный вылет по XZ: крона отходит от ствола
/// (замер AABB моделей игры: сосна 0.7…1.1, дуб 1.3, валун 3.4). Второе —
/// ТЕНЬ: солнце оригинала стои́т на высоте 0.5556 при вылете 0.8315
/// ([`crate::scene::SHADOW_PER_HEIGHT`]), значит тень уходит на 1.4966
/// высоты, и у сосны в 3.8 тайла это почти шесть тайлов.
///
/// Тень и была той жалобой владельца: объект снимался со сцены в трёх тайлах
/// от света, а его тень дотягивалась до освещённой земли — и появлялась
/// скачком, стоило объекту вернуться на сцену. У оригинала такого скачка нет
/// вовсе: туман там — ПОВЕРХНОСТЬ поверх сцены (`SetFOWElevation`,
/// `fog-of-war.md` §6.2), объект под ней рисуется и отбрасывает тень всегда —
/// в шейдерах объекта нет ни одного слагаемого тумана
/// (`data/shaders/obj/env.smx3.id3.frag`, `pvl.smx3.id0.frag`: свет, тень
/// теневой картой и дальний туман — и всё), а на видимость влияют РОВНО три
/// места интерфейса (`fog-of-war.md` §8). Снятие со сцены — наша
/// оптимизация, и она обязана быть незаметной.
fn mesh_reach(mesh: &Mesh) -> f32 {
    let Some(bevy::mesh::VertexAttributeValues::Float32x3(v)) =
        mesh.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        return HIDE_MARGIN_TILES;
    };
    let (mut r, mut top) = (0.0f32, 0.0f32);
    for p in v {
        r = r.max(p[0].abs()).max(p[2].abs());
        top = top.max(p[1]);
    }
    r + top * crate::scene::SHADOW_PER_HEIGHT + FOG_RAMP_TILES
}

/// Отступ, глубже которого объект снимается со сцены: его досягаемость, но не
/// больше потолка [`HIDE_MARGIN_TILES`] — по потолку идёт РОЖДЕНИЕ сущности,
/// и показывать то, что ещё не родилось, нечестно.
fn hide_margin(reach: f32) -> f32 {
    reach.clamp(0.0, HIDE_MARGIN_TILES)
}

/// Клетка вне обзора — узел не рисуется; под обзором — рисуется. Туман
/// бинарный (`docs/spec/fog-of-war.md` §5, §6.2: у оригинала кроны сосен
/// СРЕЗАНЫ ровно по границе черноты, внутри неё дерева нет ни пикселя).
pub(crate) fn fog_visibility(state: Vis) -> Visibility {
    match state {
        Vis::Unknown => Visibility::Hidden,
        Vis::Visible => Visibility::Inherited,
    }
}

/// Профиль вида окружения из кэша либо чтением `.prop` игры (число вариантов
/// меша и `scaleproperty`). Без копии игры — один вариант и единичный масштаб
/// (рисовать всё равно нечего).
fn kind_info(res: &mut EnvRes, sid: &'static str, dir: Option<&std::path::Path>) -> KindInfo {
    if let Some(info) = res.kinds.get(sid) {
        return *info;
    }
    let info = match dir {
        Some(dir) => KindInfo {
            variants: importer::env_mesh_variants(dir, sid).max(1),
            scale: importer::default_scale(dir, importer::RACE_ENV, sid),
        },
        None => KindInfo {
            variants: 1,
            scale: importer::ObjectScale::default(),
        },
    };
    res.kinds.insert(sid, info);
    info
}

/// Приближение для узлов и декора без исходного `Scaling` штампа (N-C127).
/// Генератор сохраняет X внутри вилки (`dogenerate.inc:1998–2023`).
/// Без матрицы используем стабильный хэш.
/// `parse_env_model` уже запёк пропорцию Z/X в вершины, поэтому добавочный
/// множитель одинаков по всем осям, в том числе у plantain.3.
fn fallback_scale(scale: &importer::ObjectScale, h: u64) -> Vec3 {
    if !scale.random {
        return Vec3::ONE;
    }
    let t = (h >> 40 & 0xffff) as f32 / 65535.0;
    Vec3::splat(scale.min_factor + (scale.max_factor - scale.min_factor) * t)
}

/// Ассеты варианта из кэша либо импорт меша+текстуры из копии игры.
#[allow(clippy::too_many_arguments)] // ассеты Bevy передаются по одному
fn env_model(
    res: &mut EnvRes,
    sid: &'static str,
    variant: usize,
    dir: Option<&std::path::Path>,
) -> Lookup {
    match res.models.get(&(sid, variant)) {
        Some(ModelSlot::Ready(a)) => return Lookup::Ready(a.clone()),
        Some(ModelSlot::Loading) => return Lookup::Wait,
        None => {}
    }
    let Some(dir) = dir else {
        res.models.insert((sid, variant), ModelSlot::Ready(None));
        return Lookup::Ready(None);
    };
    res.models.insert((sid, variant), ModelSlot::Loading);
    request_env_model(res, EnvJob::Node(sid, variant), sid, variant, dir, None);
    Lookup::Wait
}

/// Ассеты пня `pinestump<ind>` (ind = 1..4) из кэша либо импортом. Меш
/// печётся в масштабе ДЕРЕВА (`scale_override`): подмена актёра в оригинале
/// масштаб объекта не пересчитывает, пень наследует его у сосны
/// (`nature-deposits.md` §3.7), хотя у `pinestump.prop` свой `DefaultScale`.
fn stump_model(
    res: &mut EnvRes,
    ind: usize,
    tree_scale: [f32; 3],
    dir: Option<&std::path::Path>,
) -> Lookup {
    match res.stump_models.get(&ind) {
        Some(ModelSlot::Ready(a)) => return Lookup::Ready(a.clone()),
        Some(ModelSlot::Loading) => return Lookup::Wait,
        None => {}
    }
    let Some(dir) = dir else {
        res.stump_models.insert(ind, ModelSlot::Ready(None));
        return Lookup::Ready(None);
    };
    res.stump_models.insert(ind, ModelSlot::Loading);
    request_env_model(
        res,
        EnvJob::Stump(ind),
        STUMP_SID,
        ind.saturating_sub(1),
        dir,
        Some(tree_scale),
    );
    Lookup::Wait
}

/// Нормали объекта окружения: сглаженные [`importer::smooth_normals`]
/// **с обратным знаком**.
///
/// Обмотка граней `.osm` ПРОТИВОПОЛОЖНА той, из которой считает
/// `smooth_normals` (`n = (b−a)×(c−a)`): её нормаль смотрит ВНУТРЬ тела.
/// Замер по геометрии, без всякого кадра (тест
/// [`env_normals_point_outwards`]): у россыпи `stones3.osm` (39 вершин, 66
/// граней, замкнутый валун) наружу — 0 % вершин, средний
/// `dot(n, (p − центр))` = −0.857; у `stones1.osm` 12.8 % и −0.610.
/// Перевод в оси Bevy тут ни при чём: [`client::vat::to_bevy`] — поворот
/// (det = +1), обмотку он сохраняет.
///
/// Чем это стоило кадру: свет класса — `max(dot(l, n), 0)`
/// (`def.ppl.smx9.frag:16`), и на вывернутой нормали диффуз обнуляется почти
/// везде, объект остаётся на одном амбиенте. Замер сцены `game.forest-tone`
/// 2026-09-05: камень у нас 44/38/29 против 81/72/57 у оригинала при
/// текстуре `stones.dds` с медианой 49/40/27 — то есть множитель света у нас
/// 0.9, у оригинала 1.65 при потолке класса 1.355 (амбиент 0.62 + диффуз
/// 0.735, `env.mat:31-33` и `refbase.mat:88-90`).
///
/// Разворачивать нормаль К КАМЕРЕ (как делают юниты и здания) — НЕ то же
/// самое и не перенос: класс `Default` оригинала берёт нормаль как
/// есть (`def.ppl.sm.vert:15`), разворот `n.z` есть только у класса деревьев
/// id6 и только на ATI (`tree.ppl.id6.vert:17-20`).
///
/// РАСТИТЕЛЬНОСТЬ — ТА ЖЕ КОНВЕНЦИЯ (проверено кирпичом N-C17a-6, тест
/// [`vegetation_shares_the_winding_of_the_environment`]): знаковый объём при
/// обмотке из файла отрицателен у всех пород (`pine1` −35.6, `fir1` −46.6,
/// `burch1` −32.5, `oak1` −170.0) ровно как у камня (`stones3` −16.6), а
/// нормали веток при сыром знаке смотрят В ЗЕМЛЮ (доля «вверх» 0…33 %) и
/// после разворота — в небо (67…100 %). Мерило «наружу от центра тяжести» на
/// дереве вырождается (у `pine1` 40 %), потому и мерены эти два.
///
/// ЧЕМ ЭТА ФУНКЦИЯ ЯВЛЯЕТСЯ ЧЕСТНО: это ЛОКАЛЬНЫЙ КОМПЕНСАТОР чужой
/// конвенции, а не место, где конвенция задана. Знак самого
/// `importer::smooth_normals` не тронут, и на невывернутых нормалях
/// по-прежнему живут здания (`buildings/mesh.rs:103`, `buildings/warm.rs:239`)
/// и юниты (`vat::bake` — `vat.rs:100`), где невязку гасит разворот к камере
/// (`render/team_tint.wgsl:210-214`, `render/vat.wgsl:270-272`). То есть в
/// дереве сейчас ДВЕ конвенции знака; общая починка (один знак в импортёре и
/// снятие разворотов) — кирпич N-C17a-10.
fn env_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut normals = importer::smooth_normals(positions, indices);
    for n in &mut normals {
        n[0] = -n[0];
        n[1] = -n[1];
        n[2] = -n[2];
    }
    normals
}

/// Разбор одного варианта объекта окружения из Steam-копии ВНЕ ПОТОКА КАДРА
/// (кирпич N-P18). `scale_override` задаёт масштаб бейка: `None` —
/// `DefaultScale` из `.prop` (одиночный объект), `Some([1;3])` — модельные
/// единицы (объект штампа, размер даёт паттерн).
///
/// Ни одного обращения к `Assets`: наружу выходят самостоятельные `Mesh` и
/// `Image`, которые кадру остаётся залить в хранилища ([`install_env_model`]).
fn parse_env_model(
    sid: &str,
    variant: usize,
    dir: &std::path::Path,
    scale_override: Option<[f32; 3]>,
    winter: bool,
) -> Option<BuiltEnv> {
    let model = importer::load_env(dir, sid, variant)
        .map_err(|e| debug!("окружение {sid} вариант {variant}: не загрузилось ({e:#})"))
        .ok()?;
    // `DefaultScale` объекта окружения: сосна 0.475, камень 0.5, залежь своё.
    let scale = scale_override.unwrap_or(model.scale.xyz);
    let positions: Vec<[f32; 3]> = model
        .frames
        .first()?
        .iter()
        .map(|p| to_world(*p, scale))
        .collect();
    let normals = env_normals(&positions, &model.indices);
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, model.uvs.clone());
    // Хвост вершинных цветов `.osm` (`model.colors`, 101 модель окружения)
    // в меш НЕ кладётся: ветка `if(vertexColor==1)` шейдера класса
    // (`def.ppl.smx9.frag:19-23`) не исполняется никогда — юниформ
    // `vertexColor` обнуляется на каждом объекте (`FUN_0085ae2c`
    // @ `0x0085ae2c`: `0x0085aeaf xor edx,edx` / `0x0085aeb1
    // mov [eax+0x68],edx`), разбор — шапка `render/fog_veil.wgsl`. Атрибут
    // цвета к тому же поднимает `VERTEX_COLORS` и множит на цвет base_color
    // самого Bevy, то есть менял бы кадр вдвойне (тест
    // [`env_mesh_carries_no_vertex_colors`]).
    mesh.insert_indices(Indices::U32(model.indices.clone()));
    // Зима: у сезонного материала (`UseSeasonMaterial = True`) своя диффузка
    // из `UseableWinterMaterials` — `pine1` -> `pine1w`, `landstone` ->
    // `landstonew` (`pine.prop:33-43`). Розыгрыш материала при этом не
    // переигрывается: подменяется КАРТИНКА уже разыгранного, номер записи в
    // зимнем списке тот же ([`client::logic::season::winter_texture`]).
    // Несезонный объект подмены не получает — таблица его не знает.
    let texture_path = model.texture_path.as_deref().map(|tex| {
        match winter.then(|| season::winter_texture(dir, tex)).flatten() {
            Some(w) => w,
            None => tex.to_path_buf(),
        }
    });
    let image = texture_path.as_ref().and_then(|path| {
        let bytes = std::fs::read(path)
            .map_err(|e| {
                warn!(
                    "окружение {sid}: текстура {} не читается: {e}",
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
        .map_err(|e| warn!("окружение {sid}: текстура не декодируется: {e}"))
        .ok()
    });
    let reach = mesh_reach(&mesh);
    // Свойства материала восстанавливаются по ТОЙ ЖЕ картинке, что легла в
    // меш: зимой это зимний материал со своим тоном, а не летний с чужой
    // диффузкой.
    let mat = texture_path
        .as_deref()
        .and_then(|tex| material_of(dir, tex))
        .unwrap_or_else(|| refbase(dir));
    Some(BuiltEnv {
        mesh,
        image,
        mat,
        reach,
    })
}

/// Материал объекта окружения — по его диффузке.
///
/// Материал объекту разыгрывает импортёр (`RandomMaterialName` слота меша,
/// `importer::load_env`), а наружу отдаёт из него только путь текстуры и
/// признак маски покраски. Шейдеру классов `Default`/`None` нужны ещё и
/// `FrontProperties`, поэтому материал восстанавливается по картинке — по
/// той самой, которую в него положил тот же разбор.
///
/// Обратный ход однозначен: во всей поставке нет ни одной пары материалов с
/// общей диффузкой и разными свойствами (перепись всех 872 секций `.mat` —
/// тест [`env_material_is_determined_by_its_texture`]). Индекс импортёра
/// упорядочен (`BTreeMap`), так что при совпадении картинок выбор
/// повторяем от запуска к запуску.
fn material_of(
    dir: &std::path::Path,
    texture: &std::path::Path,
) -> Option<importer::text::MaterialInfo> {
    importer::text::material_index(dir)
        .values()
        .find(|info| info.texture.as_deref() == Some(texture))
        .cloned()
}

/// Шаблон материалов окружения `ref/refbase.mat` — запасной вариант, когда
/// материал объекта не нашёлся: `bmAlphaTest50`, `fcNoCull`, Ambient 0.25 /
/// Diffuse 0.78125 / Specular 0 / Shininess 16 (`refbase.mat:17-18, 81-106`).
/// Именно на него `refurl`-ом смотрят все 183 секции `env.mat`, так что
/// «неизвестный объект окружения» получает ровно те числа, что и известный
/// без своих переопределений.
fn refbase(dir: &std::path::Path) -> importer::text::MaterialInfo {
    let path = dir
        .join("data")
        .join("materials")
        .join("ref")
        .join("refbase.mat");
    importer::text::parse_mat_file(dir, &path)
        .into_iter()
        .next()
        .map(|(_, info)| info)
        .unwrap_or_default()
}

/// Разобранная модель — в кадр: только `Assets::add`.
fn install_env_model(
    built: BuiltEnv,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<FoggedMaterial>,
    images: &mut Assets<Image>,
    veil: &FogVeil,
) -> EnvAssets {
    // Смешивание и отсечение — шаблона `refbase.mat:17-18`: `bmAlphaTest50`
    // (альфа листвы — вырезка, а не полупрозрачность) и `fcNoCull` (кроны GSC
    // рассчитаны на рендер без отсечения задних граней). По `refurl` их берут
    // все 183 секции `env.mat`.
    //
    // Из `built.mat` они НЕ берутся, хотя лежат там: материал восстановлен по
    // диффузке ([`material_of`]), а картинка задаёт однозначно только свет —
    // смешивание расходится у пары водных растений `plantswateratlas` /
    // `plantswateratlastransparency` (тест
    // [`env_material_is_determined_by_its_texture`]). ДОЛГ: чтобы брать и
    // смешивание, импортёр должен отдавать наружу ИМЯ разыгранного материала
    // (`importer::load_env`), а не только путь текстуры.
    let (double_sided, cull_mode) = face_culling(importer::text::FaceCulling::NoCull);
    let blending = importer::text::BlendingMode::AlphaTest50;
    let material = materials.add(FoggedMaterial {
        base: StandardMaterial {
            base_color_texture: built.image.map(|i| images.add(i)),
            base_color: Color::WHITE,
            perceptual_roughness: 1.0,
            metallic: 0.0,
            double_sided,
            cull_mode,
            alpha_mode: alpha_mode(blending),
            ..default()
        },
        // Пелена тумана на самом объекте: у оригинала туман перекрывает
        // объекты поверхностью, а не прячет их (`fog-of-war.md` §6.2).
        // Свет — продукты «материал × свет» ЭТОГО объекта, классы
        // `Default`/`None` оригинала (`render/fog_veil.wgsl`).
        extension: veil.clone().lit(&built.mat.front),
    });
    EnvAssets {
        reach: built.reach,
        mesh: meshes.add(built.mesh),
        material,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Сущность окружения СНИМАЕТСЯ со сцены только глубоко в темноте: у
    /// кромки обзора она остаётся и гаснет пеленой материала
    /// (`docs/spec/fog-of-war.md` §6.2). Именно скачок на кромке и был тем
    /// миганием, на которое жаловался владелец.
    #[test]
    fn env_stays_on_scene_at_the_fog_edge_and_leaves_only_deep_inside() {
        let mut res = crate::fow::FowRes::default();
        res.fow = client::logic::fow::Fow::new(200.0, 200.0);
        res.fow.recompute([client::logic::fow::Source {
            x: 100.0,
            y: 100.0,
            dov: 20,
        }]);
        // Кустик без тени: досягаемость мала, отступ — свой.
        const SMALL: f32 = 3.0;
        // Сосна: вылет 0.7 + тень 3.8·1.4966 ≈ 6.2 тайла.
        const PINE: f32 = 6.2;
        // Под обзором — видно.
        assert_eq!(env_vis(&res, 100.0, 100.0, SMALL), Vis::Visible);
        assert_eq!(
            fog_visibility(env_vis(&res, 100.0, 100.0, SMALL)),
            Visibility::Inherited
        );
        // За кромкой круга клетка уже Unknown, но дерево ОСТАЁТСЯ: его гасит
        // пелена, а не скрытие сущности.
        assert_eq!(res.at(100.0, 121.0), Vis::Unknown);
        assert_eq!(env_vis(&res, 100.0, 121.0, SMALL), Vis::Visible);
        // Глубже своего отступа мелочь снимаем — там всё равно чернота.
        assert_eq!(env_vis(&res, 100.0, 124.0, SMALL), Vis::Unknown);
        assert_eq!(
            fog_visibility(env_vis(&res, 100.0, 124.0, SMALL)),
            Visibility::Hidden
        );
        // А ДЕРЕВО на том же месте остаётся: его тень оттуда ещё достаёт до
        // освещённой земли, и снятие было бы видно скачком тени (жалоба
        // владельца, круг 2).
        assert_eq!(env_vis(&res, 100.0, 124.0, PINE), Vis::Visible);
        assert_eq!(env_vis(&res, 100.0, 128.5, PINE), Vis::Unknown);
        // Выключенный туман не прячет ничего.
        res.fow.set_enabled(false);
        assert_eq!(env_vis(&res, 20.0, 20.0, SMALL), Vis::Visible);
    }

    /// Досягаемость модели считает и ТЕНЬ: половина её — вылет по XZ, вторая
    /// — высота, умноженная на [`crate::scene::SHADOW_PER_HEIGHT`].
    #[test]
    fn mesh_reach_counts_the_shadow_not_only_the_crown() {
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        );
        // Столбик: вылет 0.5 тайла, высота 4.
        mesh.insert_attribute(
            Mesh::ATTRIBUTE_POSITION,
            vec![[-0.5, 0.0, 0.5], [0.5, 4.0, -0.25], [0.0, 0.0, 0.0]],
        );
        let want = 0.5 + 4.0 * crate::scene::SHADOW_PER_HEIGHT + FOG_RAMP_TILES;
        assert!(
            (mesh_reach(&mesh) - want).abs() < 1e-4,
            "{}",
            mesh_reach(&mesh)
        );
        // Потолок отступа не превышается никогда: по нему идёт рождение.
        assert_eq!(hide_margin(99.0), HIDE_MARGIN_TILES);
        assert!(hide_margin(2.0) < HIDE_MARGIN_TILES);
    }

    /// Ни одна модель окружения игры не выходит за потолок
    /// [`HIDE_MARGIN_TILES`]: сущность рождается по потолку, и объект,
    /// которому мало этого отступа, появлялся бы рывком.
    #[test]
    fn every_env_model_fits_under_the_hide_ceiling() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return; // копии игры нет — тест-наблюдатель молчит
        };
        // Самые рослые и самые размашистые виды окружения карты.
        let mut worst = (0.0f32, String::new());
        for sid in [
            "pine",
            "pine1",
            "pine4",
            "oak",
            "oak1",
            "oak4",
            "pinesmall",
            "pinedry",
            "pinedryswamp",
            "landstone",
            "pinestump",
            "firsmall1",
        ] {
            for v in 0..importer::env_mesh_variants(&dir, sid).max(1) {
                let Some(built) = parse_env_model(sid, v, &dir, None, false) else {
                    continue;
                };
                // Разброс размера растягивает досягаемость: у сосны до 1.15.
                let r = built.reach * 1.15;
                if r > worst.0 {
                    worst = (r, format!("{sid}/{v}"));
                }
            }
        }
        assert!(worst.0 > 1.0, "модели игры не разобрались");
        assert!(
            worst.0 <= HIDE_MARGIN_TILES,
            "{} не влезает в потолок: {:.2} > {HIDE_MARGIN_TILES}",
            worst.1,
            worst.0
        );
    }

    /// Разбор `pattern.lib` в клиенте ровно ОДИН — [`load_patterns`], и зовут
    /// его только из потока задачи земли. Второй вызов (он был в
    /// `stamp_objects`, в потоке кадра) стоил 138…339 мс кадра: разборы шли
    /// ОДНОВРЕМЕННО и наперегонки писали один файл кэша
    /// `asset-cache/patterns-mine.bin` — замер круга 1 N-P20.
    /// Штампы залежей приходят из файлового кэша `importer` и стоят ЕДИНИЦЫ
    /// миллисекунд. Число закрывает гипотезу «в кадре разбирались 30 МБ
    /// `pattern.lib`»: столько там не бывает, а спайк круга 1 был 138…339 мс.
    /// Греет кэш первый вызов, меряется второй — в игре кэш к приходу кадра
    /// уже согрет задачей.
    #[test]
    fn warm_patterns_cost_milliseconds() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let _ = load_patterns(Some(&dir));
        let t = std::time::Instant::now();
        let pats = load_patterns(Some(&dir));
        let ms = t.elapsed().as_secs_f32() * 1000.0;
        assert!(!pats.is_empty(), "копия игры есть, а штампов нет");
        // Замер 2026-08-26 на машине владельца: 0.40 мс. Порог с запасом на
        // холодный диск и загруженную машину — но на два порядка ниже спайка.
        assert!(ms < 20.0, "штампы из кэша: {ms:.2} мс");
    }

    /// Кирпич N-C115: в `envnodes.rs` `.mat` разбирает ТОЛЬКО импортёр
    /// (второе чтение клиента, `logic/order_feedback.rs:127` и `:238`, этот
    /// сторож не стережёт). Иголки склеены, чтобы тест не нашёл сам себя.
    #[test]
    fn mat_is_read_only_through_the_importer() {
        let src = include_str!("envnodes.rs");
        for needle in [
            concat!("section", ".begin"),
            concat!("collect", "_files"),
            concat!("frontproperties", "."),
        ] {
            assert_eq!(
                src.matches(needle).count(),
                0,
                "{needle}: в envnodes.rs снова завёлся свой разбор .mat"
            );
        }
    }

    /// ПЕРЕПИСЬ: диффузка задаёт материал однозначно.
    ///
    /// На этом стои́т [`material_of`] — обратный ход от текстуры объекта к его
    /// `.mat`: импортёр разыгрывает материал по `.prop`, а наружу отдаёт
    /// только картинку. Если в поставке найдётся пара материалов с общей
    /// диффузкой и разными свойствами, восстановление станет догадкой — тест
    /// это покажет прежде, чем разойдётся кадр.
    #[test]
    fn env_material_is_determined_by_its_texture() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let index = importer::text::material_index(&dir);
        let mut by_texture: std::collections::BTreeMap<
            &std::path::Path,
            (&str, &importer::text::MaterialInfo),
        > = std::collections::BTreeMap::new();
        let mut mixed: Vec<String> = Vec::new();
        for (name, info) in index.iter() {
            let Some(tex) = info.texture.as_deref() else {
                continue;
            };
            if let Some((first, seen)) = by_texture.get(tex) {
                assert_eq!(
                    seen.front,
                    info.front,
                    "материалы {first} и {name} делят {} и расходятся СВЕТОМ",
                    tex.display()
                );
                if seen.blending != info.blending || seen.face_culling != info.face_culling {
                    mixed.push(format!("{first}/{name}"));
                }
            } else {
                by_texture.insert(tex, (name, info));
            }
        }
        assert!(
            by_texture.len() > 800,
            "материалов с картинкой всего {} — перепись не туда смотрит",
            by_texture.len()
        );
        // СМЕШИВАНИЕ картинка задаёт НЕ однозначно, и это ровно одни и те же
        // водные растения — летние и зимние: `plantswateratlas`
        // (`bmAlphaTest50`) и `plantswateratlastransparency`
        // (`bmTransparency`) на одном атласе, плюс их пара с суффиксом `w`.
        // Поэтому режим смешивания объекта окружения берётся из шаблона
        // `refbase.mat:17-18`, а не отсюда ([`install_env_model`]); растения
        // на воде — блок 17, до них очередь не дошла.
        assert_eq!(
            mixed,
            vec![
                "plantswateratlas/plantswateratlastransparency".to_string(),
                "plantswateratlastransparencyw/plantswateratlasw".to_string(),
            ],
            "пар материалов с общей картинкой и разным смешиванием стало больше"
        );
    }

    /// Обратный ход на живом объекте: у россыпи камней `stones` переопределён
    /// амбиент 0.4 (`env.mat:31-33`), остальное — шаблон `refbase.mat`
    /// (`bmAlphaTest50`, `fcNoCull`, D 0.78125, S 0, shininess 16).
    #[test]
    fn env_material_comes_from_the_game_mat() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let want = importer::text::find_material(&dir, "stones").expect("материал stones");
        let got = material_of(&dir, want.texture.as_deref().expect("диффузка stones"))
            .expect("материал по диффузке");
        assert_eq!(got.front, want.front, "свойства света");
        assert_eq!(got.front.ambient.r, 0.4, "амбиент камней env.mat:31-33");
        assert_eq!(
            got.front.diffuse.r, 0.78125,
            "диффуз приходит по refurl из refbase.mat:88-90"
        );
        assert_eq!(got.front.shininess, 16, "refbase.mat:105");
        assert_eq!(got.blending, importer::text::BlendingMode::AlphaTest50);
        assert_eq!(got.face_culling, importer::text::FaceCulling::NoCull);

        // Запасной вариант — тот же шаблон, а не умолчания OpenGL: объект без
        // найденного материала обязан выглядеть как объект без своих
        // переопределений.
        let base = refbase(&dir);
        assert_eq!(base.front.ambient.r, 0.25, "refbase.mat:82-84");
        assert_eq!(base.front.diffuse.r, 0.78125, "refbase.mat:88-90");
        assert_eq!(base.front.specular.r, 0.0, "refbase.mat:100-102");
        assert_eq!(base.front.shininess, 16, "refbase.mat:105");
        assert_eq!(base.blending, importer::text::BlendingMode::AlphaTest50);
        assert_eq!(base.face_culling, importer::text::FaceCulling::NoCull);
    }

    /// ЗНАК НОРМАЛИ — по геометрии, а не по кадру.
    ///
    /// У замкнутого тела нормаль обязана смотреть ОТ центра: `dot(n, p −
    /// центр) > 0`. Россыпь `stones3` — 39 вершин и 66 граней, выпуклый
    /// валун: сырой [`importer::smooth_normals`] даёт наружу 0 % вершин
    /// (средний dot −0.857), [`env_normals`] — все 100 %. Пока знак был
    /// вывернут, диффуз `max(dot(l, n), 0)` (`def.ppl.smx9.frag:16`)
    /// обнулялся на всём окружении, и объекты жили на одном амбиенте.
    #[test]
    fn env_normals_point_outwards() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        for (sid, variant) in [("stones3", 0), ("stones1", 0), ("landstone1", 0)] {
            let model = importer::load_env(&dir, sid, variant).expect("модель загрузилась");
            let positions: Vec<[f32; 3]> = model.frames[0]
                .iter()
                .map(|p| to_world(*p, model.scale.xyz))
                .collect();
            let centre = positions.iter().fold([0.0f32; 3], |mut a, p| {
                for k in 0..3 {
                    a[k] += p[k] / positions.len() as f32;
                }
                a
            });
            let share = |normals: &[[f32; 3]]| {
                let mut out = 0usize;
                let mut total = 0usize;
                for (n, p) in normals.iter().zip(&positions) {
                    let r = [p[0] - centre[0], p[1] - centre[1], p[2] - centre[2]];
                    let len = (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt();
                    if len < 1e-6 {
                        continue;
                    }
                    total += 1;
                    if n[0] * r[0] + n[1] * r[1] + n[2] * r[2] > 0.0 {
                        out += 1;
                    }
                }
                out as f32 / total as f32
            };
            let raw = share(&importer::smooth_normals(&positions, &model.indices));
            let ours = share(&env_normals(&positions, &model.indices));
            assert!(
                raw < 0.4,
                "{sid}: сырая нормаль вдруг смотрит наружу у {raw:.3} вершин — обмотка .osm сменилась"
            );
            assert!(
                ours > 0.6,
                "{sid}: нормаль окружения смотрит наружу лишь у {ours:.3} вершин"
            );
        }
        // У выпуклого валуна ответ ровный: 0 % против 100 %.
        let model = importer::load_env(&dir, "stones3", 0).expect("stones3");
        let positions: Vec<[f32; 3]> = model.frames[0]
            .iter()
            .map(|p| to_world(*p, model.scale.xyz))
            .collect();
        let raw = importer::smooth_normals(&positions, &model.indices);
        let ours = env_normals(&positions, &model.indices);
        for (a, b) in raw.iter().zip(&ours) {
            assert_eq!([-a[0], -a[1], -a[2]], *b, "знак развернулся не целиком");
        }
    }

    /// Вершинные цвета `.osm` до меша НЕ доезжают — и это перенос, а не
    /// упрощение.
    ///
    /// Хвост цветов в файле есть (101 модель окружения, `UnitModel::colors`),
    /// но множит он свет только внутри `if(vertexColor==1)`
    /// (`def.ppl.smx9.frag:19-23`), а юниформ `vertexColor` в оригинале
    /// тождественно нулевой: привязывается он единственным местом
    /// (`FUN_00859eb4` @ `0x00859eb4`, ветка `PTR_s_vertexColor_008fac3c`,
    /// значение из `*(int*)(состояние + 0x68)`), а настройка состояния на
    /// отрисовку `FUN_0085ae2c` @ `0x0085ae2c` обнуляет это поле на каждом
    /// объекте (`0x0085aea9 mov eax,[ebx+0xc0]`, `0x0085aeaf xor edx,edx`,
    /// `0x0085aeb1 mov [eax+0x68],edx`) прямо перед выбором шейдера.
    ///
    /// Круг 1 кирпича N-C17a-4 клал атрибут в меш и множил свет на
    /// `цвет × 2.5` — тон крон сходился с оригиналом механизмом, которого у
    /// оригинала нет (среднее `gl_Color.r` у `pine1` 0.6434, то есть свет был
    /// завышен на 61 %). Тест держит снятие.
    #[test]
    fn env_mesh_carries_no_vertex_colors() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        // Хвост в файле на месте — иначе тест сторожил бы пустоту.
        let model = importer::load_env(&dir, "spruce1", 0).expect("ель загрузилась");
        assert!(
            model.colors.is_some(),
            "у ели пропал цветовой хвост — тогда сторожить нечего"
        );
        let built = parse_env_model("spruce1", 0, &dir, None, false).expect("ель разобралась");
        assert!(
            built.mesh.attribute(Mesh::ATTRIBUTE_COLOR).is_none(),
            "вершинные цвета снова в меше: у оригинала vertexColor = 0"
        );
        // И в самом шейдере (не в комментариях) не осталось ни ветки, ни
        // множителя.
        for line in include_str!("render/fog_veil.wgsl")
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
        {
            assert!(
                !line.contains("VERTEX_COLORS") && !line.contains("in.color"),
                "в коде шейдера окружения снова вершинный цвет: {line}"
            );
        }
        // Материал объекта приехал из `.mat`, а не из умолчаний.
        assert_eq!(
            built.mat.blending,
            importer::text::BlendingMode::AlphaTest50
        );
        assert!(built.mat.front.diffuse.r > 0.0, "диффуз материала ели");
    }

    /// ЗИМА: у сезонного объекта разбор берёт диффузку из
    /// `UseableWinterMaterials` (`spruce1` -> `spruce1w`, `spruce.prop`), и
    /// свойства материала восстанавливаются по НЕЙ же — иначе объект получил
    /// бы зимнюю картинку с летним тоном.
    ///
    /// Розыгрыш при этом не переигрывается: тот же `variant` даёт тот же
    /// номер записи, а зимний список стоит запись в запись против летнего
    /// (`client::logic::season`).
    #[test]
    fn winter_env_model_takes_the_winter_diffuse() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        for variant in 0..3usize {
            let summer = parse_env_model("spruce1", variant, &dir, None, false).expect("ель, лето");
            let winter = parse_env_model("spruce1", variant, &dir, None, true).expect("ель, зима");
            let s = summer.mat.texture.as_deref().expect("летняя картинка");
            let w = winter.mat.texture.as_deref().expect("зимняя картинка");
            let sname = s.file_stem().and_then(|n| n.to_str()).expect("имя");
            let wname = w.file_stem().and_then(|n| n.to_str()).expect("имя");
            assert_eq!(
                wname,
                format!("{sname}w"),
                "вариант {variant}: {sname} -> {wname}"
            );
            assert!(w.is_file(), "{w:?} нет на диске");
            // Меш от сезона не зависит — зима меняет только материал.
            assert_eq!(
                summer.mesh.count_vertices(),
                winter.mesh.count_vertices(),
                "вариант {variant}: зима подменила меш"
            );
        }
        // Несезонный объект (у залежи `UseSeasonMaterial` нет) зимой тот же.
        let a = parse_env_model("minegold", 0, &dir, None, false).expect("залежь, лето");
        let b = parse_env_model("minegold", 0, &dir, None, true).expect("залежь, зима");
        assert_eq!(a.mat.texture, b.mat.texture, "залежь не сезонная");
    }

    #[test]
    fn mine_patterns_are_parsed_in_one_place() {
        // Иголка склеена, чтобы тест не нашёл сам себя.
        let needle = concat!("load_mine", "_patterns");
        let n = include_str!("envnodes.rs").matches(needle).count();
        assert_eq!(n, 1, "разбор штампов залежей обязан остаться один");
    }

    /// Кадр справочники окружения НЕ считает: он берёт их из [`EnvRes`], куда
    /// их кладёт задача земли, и до этой минуты узел ждёт кадра. Уже занятый
    /// ключ повторной выдачей не переписывается.
    #[test]
    fn env_res_takes_warm_once() {
        let mut res = EnvRes::default();
        assert!(!res.env_ready(), "до задачи справочников нет");
        res.take_warm(EnvWarm {
            patterns: Vec::new(),
            stamp_variants: vec![("plantain3".to_string(), 3)],
            kinds: Vec::new(),
        });
        assert!(res.env_ready());
        assert_eq!(res.stamp_variants.get("plantain3"), Some(&3));
        // Второй заход не затирает принятое.
        res.take_warm(EnvWarm {
            patterns: vec![importer::pattern::Pattern {
                name: "mng_1".to_string(),
                width: 0,
                height: 0,
                objects: Vec::new(),
            }],
            stamp_variants: vec![("plantain3".to_string(), 9)],
            kinds: Vec::new(),
        });
        assert_eq!(res.patterns.as_ref().map(Vec::len), Some(0));
        assert_eq!(res.stamp_variants.get("plantain3"), Some(&3));
    }

    /// Горные меши доезжают до кадра тем же путём, что трава: `terrainmesh1…4`
    /// лежат в таблице пород ДЕКОРОМ (`data/patterns.rs`, `initial.inc:47-68`),
    /// `art_prop` даёт им их же `.prop`, а `.osm` читается импортёром.
    ///
    /// Числа модели — `terrain-relief.md` §4.3; масштаб 0.5 — `DefaultScale`
    /// шаблона гор (`ref/refmountain.prop:210-213`, `RandomScale = False`
    /// там же `:215`), поэтому в мире меш выходит 13 × 13 × 4.8 тайла.
    #[test]
    fn mountain_meshes_are_decor_and_load_from_the_game() {
        for (i, side) in [(1usize, 27.91f32), (2, 26.32), (3, 25.92), (4, 25.34)] {
            let name = format!("terrainmesh{i}");
            let art = data::patterns::art_index(&name);
            assert_ne!(art, 0, "{name} — порода штампа");
            assert_eq!(data::patterns::art_kind(art), data::patterns::STAMP_DECOR);
            assert_eq!(data::patterns::art_prop(art), Some(name.as_str()));
            let Ok(dir) = importer::find_game_dir(None) else {
                continue; // копии игры нет — тест-наблюдатель молчит
            };
            let scale = importer::default_scale(&dir, importer::RACE_ENV, &name);
            assert!(
                (scale.uniform() - 0.5).abs() < 1e-6 && !scale.random,
                "{name}: {scale:?}"
            );
            let m = importer::load_env(&dir, &name, 0).expect("осм горы");
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for v in &m.frames[0] {
                for k in 0..3 {
                    lo[k] = lo[k].min(v[k]);
                    hi[k] = hi[k].max(v[k]);
                }
            }
            assert!(
                (hi[0] - lo[0] - side).abs() < 0.01,
                "{name}: ширина {} вместо {side}",
                hi[0] - lo[0]
            );
        }
    }

    #[test]
    fn env_sid_maps_resource_kinds() {
        // Узел БЕЗ породы (залежь, поле, редактор, старый реплей) — фолбэк.
        assert_eq!(env_sid(RES_WOOD, 0), Some("pine"));
        assert_eq!(env_sid(RES_STONE, 0), Some("landstone"));
        assert_eq!(env_sid(RES_GOLD, 0), Some("minegold"));
        assert_eq!(env_sid(RES_IRON, 0), Some("mineiron"));
        assert_eq!(env_sid(RES_COAL, 0), Some("minecoal"));
        // Еда — клетка поля пшеницы (`field.prop`), а не «ничего»: до пакета
        // Ф-клиент здесь стоял None, и поля не было видно вовсе.
        assert_eq!(env_sid(RES_FOOD, 0), Some("field"));
        assert!(!is_deposit(RES_FOOD));
    }

    /// Окружение «готово» только после обхода: до первого прохода
    /// [`EnvRes::env_complete`] обязан быть ложным, иначе экран загрузки
    /// погаснет на пустой сцене — ровно тот чёрный провал, ради которого он
    /// заведён.
    #[test]
    fn environment_is_not_complete_before_the_first_sweep() {
        let mut res = EnvRes::default();
        assert!(!res.env_complete(), "обхода ещё не было — не готово");
        res.pending = Some(3);
        assert!(!res.env_complete(), "трое ждут рождения — не готово");
        res.pending = Some(0);
        assert!(res.env_complete(), "никто не ждёт — готово");
    }

    /// Порода из штампа побеждает фолбэк: генератор оригинала ставит не
    /// «дерево», а конкретный объект, и `.prop` у него свой.
    #[test]
    fn species_from_the_stamp_wins_over_the_kind_fallback() {
        let art = |b: &str| data::patterns::art_index(b);
        assert_eq!(env_sid(RES_WOOD, art("pine1")), Some("pine"));
        assert_eq!(env_sid(RES_WOOD, art("pinesmall1")), Some("pinesmall"));
        assert_eq!(env_sid(RES_WOOD, art("spruce1")), Some("spruce"));
        assert_eq!(env_sid(RES_WOOD, art("firsmall1")), Some("firsmall"));
        assert_eq!(env_sid(RES_WOOD, art("oak")), Some("oak"));
        assert_eq!(
            env_sid(RES_WOOD, art("pinedryswamp1")),
            Some("pinedryswamp")
        );
        // Камень: у оригинала это `stones*`/`smallstones*`, а `landstone`
        // в ресурсных штампах не встречается ВООБЩЕ — отсюда баг 11.
        assert_eq!(env_sid(RES_STONE, art("stones3")), Some("stones3"));
        assert_eq!(
            env_sid(RES_STONE, art("smallstones.2")),
            Some("smallstones2")
        );
        // Незнакомое имя породы не даёт индекса и роняет в фолбэк. Само
        // `landstone` в таблице теперь есть, но ДЕКОРОМ (валун без ресурса):
        // ресурсным камнем оригинал его не считает, отсюда и был баг 11.
        assert_eq!(art("такой-породы-нет"), 0);
        assert_eq!(env_sid(RES_STONE, 0), Some("landstone"));
        assert_eq!(
            data::patterns::art_kind(art("landstone")),
            data::patterns::STAMP_DECOR
        );
        // Породу спрашивают только у дерева и камня: у залежи в этом поле
        // будет лежать ДРУГОЕ (штамп паттерна), и путать их нельзя.
        assert_eq!(env_sid(RES_GOLD, art("pine1")), Some("minegold"));
    }

    /// Живые файлы игры: у клетки поля три меша (`RandomMeshName`,
    /// `field.prop:33-38`), масштаб `DefaultScale = 0.03605085`
    /// (`field.prop:141-143`) и габарит патча ≈ 2.11 × 1.87 тайла
    /// (`field-growth.md` §4, замер по `field1.osm`).
    #[test]
    fn field_meshes_and_scale_come_from_the_game() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        assert_eq!(importer::env_mesh_variants(&dir, "field"), 3);
        let scale = importer::default_scale(&dir, importer::RACE_ENV, "field");
        assert!((scale.uniform() - 0.036_050_85).abs() < 1e-9, "{scale:?}");
        assert!(!scale.random, "RandomScale = False (`field.prop:145`)");
        let m = importer::load_env(&dir, "field", 0).expect("field1.osm");
        assert_eq!(m.frames.len(), 1, "у поля нет анимации (§6.7)");
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for v in &m.frames[0] {
            for k in 0..3 {
                lo[k] = lo[k].min(v[k] * scale.uniform());
                hi[k] = hi[k].max(v[k] * scale.uniform());
            }
        }
        assert!(
            (hi[0] - lo[0] - 2.110).abs() < 0.01,
            "ширина {}",
            hi[0] - lo[0]
        );
        assert!(
            (hi[1] - lo[1] - 1.872).abs() < 0.01,
            "глубина {}",
            hi[1] - lo[1]
        );
        assert!(
            (hi[2] - lo[2] - 0.738).abs() < 0.01,
            "высота {}",
            hi[2] - lo[2]
        );
        // Патч стоит НА земле, а не наполовину в ней: низ меша чуть ниже нуля
        // (замер −0.0597 тайла), то есть колосья «вкопаны» и щели между
        // пшеницей и травой нет — ставим клетку прямо на y = 0, без подъёма.
        assert!((-0.07..=0.0).contains(&lo[2]), "низ патча {}", lo[2]);
    }

    /// Все восемь стадий (и зимние дубли) находят свою текстуру, а яркость
    /// берётся из `env.mat`: 0.78125 у всех, кроме созревшего поля —
    /// у него тёплое (0.9098, 0.8549, 0.7647), `env.mat:52-69`.
    #[test]
    fn field_stage_materials_resolve() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let all = [
            FieldMat::Grow1,
            FieldMat::Grow2,
            FieldMat::Grow3,
            FieldMat::Grow4,
            FieldMat::Ripe,
            FieldMat::Eaten1,
            FieldMat::Eaten2,
            FieldMat::Stubble,
        ];
        for m in all {
            for winter in [false, true] {
                let name = m.name(winter);
                let info = importer::text::find_material(&dir, name)
                    .unwrap_or_else(|| panic!("нет материала {name}"));
                let tex = info
                    .texture
                    .as_deref()
                    .unwrap_or_else(|| panic!("нет текстуры материала {name}"));
                assert!(tex.is_file(), "{name}: {} не файл", tex.display());
                assert_eq!(
                    tex.file_name().and_then(|f| f.to_str()),
                    Some(format!("{name}.dds").as_str()),
                    "стадия {m:?} взяла чужую текстуру {}",
                    tex.display()
                );
                // `unlit` у пшеницы — не догадка рендера, а числа файла:
                // от света стадии не достаётся ничего (`env.mat:83-88` —
                // Ambient и Diffuse у `field1`; альфа единичная приходит из
                // шаблона, `refbase.mat:85`, `:91`).
                let black = importer::text::Rgba::splat(0.0);
                assert_eq!(info.front.ambient, black, "{name}: ambient");
                assert_eq!(info.front.diffuse, black, "{name}: diffuse");
                // Режим и отсечение стадии не задают — их даёт `refurl`
                // (`env.mat:71` → `refbase.mat:17-18`).
                assert_eq!(
                    alpha_mode(info.blending),
                    AlphaMode::Mask(0.5),
                    "{name}: смешивание"
                );
                assert_eq!(
                    face_culling(info.face_culling),
                    (true, None),
                    "{name}: грани"
                );
                let e = info.front.emission;
                // Множитель материала в НАШЕМ линейном конвейере — `E^2.2`
                // (`field-growth-colorspace.md` §4, §5.2, §7 п. 1): в файле
                // число sRGB, у нас текстура сэмплится уже линейной.
                let l = emission_to_linear(e);
                if m == FieldMat::Ripe {
                    assert!((e.r - 0.909_803_9).abs() < 1e-6, "{name}: {e:?}");
                    assert!((e.g - 0.854_902).abs() < 1e-6, "{name}: {e:?}");
                    assert!((e.b - 0.764_705_9).abs() < 1e-6, "{name}: {e:?}");
                    assert!((l.red - 0.812_242).abs() < 1e-6, "{name}: {l:?}");
                    assert!((l.green - 0.708_298).abs() < 1e-6, "{name}: {l:?}");
                    assert!((l.blue - 0.554_227).abs() < 1e-6, "{name}: {l:?}");
                } else {
                    assert_eq!([e.r, e.g, e.b], [0.781_25; 3], "{name}");
                    for c in [l.red, l.green, l.blue] {
                        assert!((c - 0.580_949).abs() < 1e-6, "{name}: {l:?}");
                    }
                }
            }
        }
    }

    /// Байтовый выход пшеницы (`field-growth-colorspace.md` §7 п. 2-3).
    ///
    /// Оригинал пишет в свой `GL_RGBA8` ровно `C = E * T`, обе величины в
    /// гамме. Мы гоняем тот же тексел через линейный конвейер: сэмпл
    /// `L = srgb_to_linear(T)`, множитель `E^2.2`, кодирование кадра обратно
    /// в sRGB. Тест проверяет, что круг сходится к байтам оригинала —
    /// допуск §5.2 (от −3 до +2 байта по всему диапазону `T`).
    ///
    /// Тона и тумана здесь нет намеренно: они экранные, действуют на кадр
    /// оригинала и на наш ОДИНАКОВО (`tone.frag:22-23` против
    /// `render/tone.wgsl`) и множитель материала не меняют.
    #[test]
    fn field_emission_matches_original_bytes() {
        // Круг: байт текстуры -> наш кадр, байт.
        let ours = |t: u8, mul: f32| -> f32 {
            let l = Srgba::gamma_function(f32::from(t) / 255.0);
            255.0 * Srgba::gamma_function_inverse(l * mul)
        };
        // Оригинал: тот же байт, но всё в гамме — `C = E * T`.
        let orig = |t: u8, e: f32| f32::from(t) * e;

        let grow = emission_to_linear(importer::text::Rgba::splat(0.781_25));
        let ripe = emission_to_linear(importer::text::Rgba {
            r: 0.909_803_9,
            g: 0.854_902,
            b: 0.764_705_9,
            a: 1.0,
        });

        // Растущая пшеница, весь диапазон текселя: не больше 3 байт мимо.
        for t in 0..=255u8 {
            let d = ours(t, grow.red) - orig(t, 0.781_25);
            assert!((-3.0..=2.0).contains(&d), "T={t}: расхождение {d} байта");
        }
        // Созревшее поле — тоже весь диапазон, но по ТРЁМ каналам: серый
        // `grow` их не покрывает, а самый узкий запас до допуска именно у
        // синего (минимум −2.774 байта при пороге −3).
        for (mul, e, ch) in [
            (ripe.red, 0.909_803_9_f32, 'R'),
            (ripe.green, 0.854_902, 'G'),
            (ripe.blue, 0.764_705_9, 'B'),
        ] {
            for t in 0..=255u8 {
                let d = ours(t, mul) - orig(t, e);
                assert!(
                    (-3.0..=2.0).contains(&d),
                    "созревшее {ch}, T={t}: расхождение {d} байта"
                );
            }
        }
        // Опорные точки §5.2 и §7 п. 2.
        assert!(
            (ours(255, grow.red) - 199.0).abs() <= 3.0,
            "T=255: {}",
            ours(255, grow.red)
        );
        assert!(
            (ours(128, grow.red) - 100.0).abs() <= 2.0,
            "T=128: {}",
            ours(128, grow.red)
        );

        // Созревшее поле — тёплая тройка (232, 218, 195).
        let ripe_out = [
            ours(255, ripe.red),
            ours(255, ripe.green),
            ours(255, ripe.blue),
        ];
        for (out, want) in ripe_out.iter().zip([232.0, 218.0, 195.0]) {
            assert!((out - want).abs() <= 3.0, "созревшее: {ripe_out:?}");
        }
        // §7 п. 3: тройки РАЗНЫЕ — у созревшего B/R = 195/232, у растущего 1.
        assert!(
            (ripe_out[2] / ripe_out[0] - 0.840_5).abs() < 0.01,
            "созревшее поле потеряло тёплый оттенок: {ripe_out:?}"
        );
        assert!(
            (ours(255, grow.blue) / ours(255, grow.red) - 1.0).abs() < 1e-6,
            "растущее поле не серое"
        );
    }

    #[test]
    fn seasonal_field_decal_caches_the_selected_dds_for_one_map() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let mut meshes = Assets::default();
        let mut materials = Assets::default();
        let mut images = Assets::default();
        let veil = FogVeil::default();
        for (winter, name) in [
            (false, "envfieldd"),
            (true, "envfielddw"),
            (false, "envfieldd"),
        ] {
            let mut res = EnvRes {
                winter,
                ..default()
            };
            let mut build = |dir| {
                field_decal(
                    &mut res,
                    dir,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                    &veil,
                )
                .unwrap()
            };
            let first = build(Some(dir.as_path()));
            assert_eq!(build(None).material, first.material);
            let mat = &materials.get(&first.material).unwrap().base;
            assert_eq!(mat.alpha_mode, AlphaMode::Blend);
            let expected = importer::decal::decal_texture(&dir, name).unwrap();
            let handle = load_dds(&expected, &mut images).unwrap();
            let actual = images
                .get(mat.base_color_texture.as_ref().unwrap())
                .unwrap();
            assert!(actual.data.is_some() && actual.data == images.get(&handle).unwrap().data);
        }
    }

    /// Декаль поля: пятно `envfieldd` со стороной `60 · 0.03605085 · 1.3 =
    /// 2.8119663` тайла — ШИРЕ шага решётки 1.6981, поэтому пашня сплошная
    /// (`misc.script:4299-4300`, §3.2).
    #[test]
    fn field_decal_is_wider_than_the_grid_step() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let tex = importer::decal::decal_texture(&dir, "envfieldd").expect("envfieldd");
        assert!(tex.is_file(), "{}", tex.display());
        let scale = importer::default_scale(&dir, importer::RACE_ENV, "field").uniform();
        let size = FIELD_DECAL_SCALE * scale * importer::decal::TEX_SCALE_FIX;
        assert!((size - 2.811_966_3).abs() < 1e-6, "сторона декали {size}");
        assert!(size > 1.6981, "пятно уже шага решётки — пашня распадётся");
    }

    /// Патч разворачивается тем же углом, что и решётка посева: шаг решётки
    /// (`sim::field::seed_cells`) и модельная ось +X патча смотрят в одну
    /// сторону. Иначе прямоугольные патчи легли бы косо к рядам.
    #[test]
    fn field_patch_aligns_with_the_seed_grid() {
        let cells =
            sim::field::seed_cells(sim::V2::new(sim::Fx::from_num(20), sim::Fx::from_num(20)));
        // Шаг вдоль ряда (i и i+1) в мировых осях клиента.
        let a = cells[0];
        let b = cells[1];
        let step = Vec2::new((b.x - a.x).to_num::<f32>(), (b.y - a.y).to_num::<f32>()).normalize();
        // Модельная ось +X после `vat::to_bevy` смотрит в −X мира; поворот
        // сущности доворачивает её на 135°.
        let yaw = ENV_YAW_OFFSET - FIELD_ROLL_DEG.to_radians();
        let axis = Quat::from_rotation_y(yaw) * Vec3::new(-1.0, 0.0, 0.0);
        let axis = Vec2::new(axis.x, axis.z);
        assert!(
            (axis - step).length() < 1e-3,
            "ось патча {axis:?} против шага решётки {step:?}"
        );
    }

    /// Углы воронки жёстко заданы ресурсом — никакой случайности
    /// (`docs/spec/nature-deposits.md` §3.2, §7 п. 2).
    #[test]
    fn funnel_angles_are_fixed_per_resource() {
        assert_eq!(funnel_yaw_deg(RES_GOLD), 0.0);
        assert_eq!(funnel_yaw_deg(RES_IRON), -90.0);
        assert_eq!(funnel_yaw_deg(RES_COAL), 100.0);
        assert!(is_deposit(RES_GOLD) && is_deposit(RES_IRON) && is_deposit(RES_COAL));
        assert!(!is_deposit(RES_WOOD) && !is_deposit(RES_STONE));
    }

    /// Продавливание земли: дно на 0.33 тайла ниже нуля (1.06 модельной
    /// единицы × 0.3152 × запас), к краю чаши сходит в ноль и НЕ выходит за
    /// 4.6 модельной единицы — иначе вокруг ямы видна зелёная терраса.
    #[test]
    fn pit_dip_matches_funnel_bowl() {
        let pits = DepositPits {
            pits: vec![DepositPit {
                center: Vec2::new(10.0, 20.0),
                scale: 0.3152,
            }],
            depth: sample_profile(&[(0.0, 1.70), (5.0, 1.70), (5.5, 0.65), (6.0, 0.0)]),
        };
        // Дно: 1.70 модельной единицы × масштаб = 0.536 тайла.
        let center = pits.dip(10.0, 20.0);
        assert!(
            (center - 1.70 * 0.3152).abs() < 1e-3,
            "глубина дна {center}"
        );
        // Плоское дно держится до 5 модельных единиц (1.58 тайла).
        assert!((pits.dip(11.5, 20.0) - center).abs() < 1e-3);
        // Борт поднимается к нулю к 6 единицам (1.89 тайла) и дальше нуля нет.
        let wall = pits.dip(10.0 + 5.7 * 0.3152, 20.0);
        assert!(wall > 0.0 && wall < center, "борт {wall}");
        assert_eq!(pits.dip(10.0 + 2.0, 20.0), 0.0);
        assert_eq!(pits.dip(10.0, 20.0 + 3.0), 0.0);
    }

    /// Яма — НИЖНЯЯ ОГИБАЮЩАЯ чаши: ни одна вершина воронки не оказывается
    /// ниже земли под собой. Иначе плоский четырёхугольник клетки вылезает
    /// зелёным пятном ПОСРЕДИ каменной укладки — тот самый брак П7, который
    /// владелец увидел на `_p7.dep.ours.png` (профиль считался по средней
    /// высоте −0.83 там, где дно на −1.55).
    ///
    /// Земля берётся так же, как её строит `scene::ground_mesh`: сетка с шагом
    /// 1/`PIT_SUBDIV` тайла, внутри четырёхугольника высота линейна, значит
    /// самая высокая точка квада — минимальная глубина его углов.
    #[test]
    fn pit_never_pokes_through_funnel() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let node = (RES_GOLD, 0u16, 40.0f32, 55.0f32);
        let pats = load_patterns(Some(&dir));
        let pits = deposit_pits(std::iter::once(node), &pats, Some(&dir));
        let pit = pits.pits[0];
        let m = importer::load_env(&dir, "minegold", 0).unwrap();
        let step = 1.0 / crate::scene::PIT_SUBDIV as f32;
        for v in &m.frames[0] {
            // Профиль ямы радиальный, поэтому поворот и зеркало осей
            // `vat::to_bevy` на проверку не влияют: важен только радиус.
            let (wx, wy) = (
                pit.center.x + v[0] * pit.scale,
                pit.center.y + v[1] * pit.scale,
            );
            let (gx, gy) = ((wx / step).floor() * step, (wy / step).floor() * step);
            let worst = [(0.0, 0.0), (step, 0.0), (0.0, step), (step, step)]
                .iter()
                .map(|(dx, dy)| pits.dip(gx + dx, gy + dy))
                .fold(f32::MAX, f32::min);
            let mesh_y = v[2] * pit.scale;
            assert!(
                -worst <= mesh_y + 1e-4,
                "земля {} выше вершины воронки {mesh_y} на радиусе {}",
                -worst,
                (v[0] * v[0] + v[1] * v[1]).sqrt()
            );
        }
    }

    /// Штамп и продавливание выбирают ОДИН И ТОТ ЖЕ паттерн по координатам
    /// узла: иначе яма окажется не под воронкой (пропуск без копии игры).
    #[test]
    fn pit_center_follows_pattern_funnel() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let node = (RES_COAL, 0u16, 40.0f32, 55.0f32);
        let pats = load_patterns(Some(&dir));
        let pits = deposit_pits(std::iter::once(node), &pats, Some(&dir));
        assert_eq!(pits.pits.len(), 1);
        // Уголь: масштаб воронки в паттернах 0.3231 (§4.1).
        assert!(
            (pits.pits[0].scale - 0.3231).abs() < 1e-4,
            "{}",
            pits.pits[0].scale
        );
        // Центр ямы отличается от узла ровно на смещение воронки в штампе
        // (0, +0.25 или +0.5 тайла у mnc_*).
        let d = pits.pits[0].center - Vec2::new(node.2, node.3);
        assert_eq!(d.x, 0.0);
        assert!(d.y.abs() <= 0.5 + 1e-6, "смещение воронки {d:?}");
    }

    /// Пороги броска пня — буквально `ontagstates.inc:52-63`, а по полю
    /// координат распределение сходится к 10/20/50/20 %.
    #[test]
    fn stump_variant_follows_the_original_thresholds() {
        assert_eq!(stump_ind(0.95), 2, "rnd > 0.9 → pinestump2");
        assert_eq!(stump_ind(0.9), 3, "строгое сравнение: 0.9 уже не 2");
        assert_eq!(stump_ind(0.8), 3);
        assert_eq!(stump_ind(0.7), 1, "0.7 падает в ветку > 0.20");
        assert_eq!(stump_ind(0.21), 1);
        assert_eq!(stump_ind(0.2), 4, "0.20 включительно — плоский спил");
        assert_eq!(stump_ind(0.0), 4);
        // Распределение по 64×64 узлам: доли обязаны лечь около 10/20/50/20.
        let mut hits = [0usize; 5];
        for tx in 0..64 {
            for ty in 0..64 {
                hits[stump_ind(stump_roll(env_hash(tx as f32, ty as f32)))] += 1;
            }
        }
        let n = 64.0 * 64.0;
        let share = |i: usize| hits[i] as f32 / n;
        assert!((share(2) - 0.10).abs() < 0.03, "pinestump2: {}", share(2));
        assert!((share(3) - 0.20).abs() < 0.03, "pinestump3: {}", share(3));
        assert!((share(1) - 0.50).abs() < 0.03, "pinestump1: {}", share(1));
        assert!((share(4) - 0.20).abs() < 0.03, "pinestump4: {}", share(4));
    }

    /// Второй бросок оригинала: у варианта 1 масштаб ×(0.8 + random·0.5),
    /// у остальных множителя нет вовсе (`ontagstates.inc:69-74`, бросок `:71`).
    #[test]
    fn stump_extra_scale_only_for_variant_one() {
        for h in [0u64, 1, 0x1234_5678_9abc_def0, u64::MAX] {
            assert_eq!(stump_scale_factor(2, h), 1.0);
            assert_eq!(stump_scale_factor(3, h), 1.0);
            assert_eq!(stump_scale_factor(4, h), 1.0);
            let f = stump_scale_factor(1, h);
            assert!((0.8..=1.3).contains(&f), "множитель вне вилки: {f}");
        }
        assert_eq!(stump_scale_factor(1, 0), 0.8);
        assert!((stump_scale_factor(1, u64::MAX) - 1.3).abs() < 1e-6);
        // Бросок пня и бросок размера — РАЗНЫЕ биты хэша: иначе крошечный
        // пенёк всегда получал бы один и тот же размер.
        let a = env_hash(10.0, 20.0);
        let b = env_hash(11.0, 20.0);
        assert!(
            stump_roll(a) != stump_roll(b) || stump_scale_factor(1, a) != stump_scale_factor(1, b)
        );
    }

    /// Живые файлы игры: у пня четыре меша `pinestump1..4`, а материал
    /// вариантных дублей не имеет — импортёр обязан отдать общий `pinestump`
    /// (`env.mat:438`), как ставит его оригинал.
    #[test]
    fn stump_meshes_and_material_come_from_the_game() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        assert_eq!(importer::env_mesh_variants(&dir, STUMP_SID), 4);
        for ind in 1..=4usize {
            let m = importer::load_env(&dir, STUMP_SID, ind - 1)
                .unwrap_or_else(|e| panic!("pinestump{ind}: {e:#}"));
            let tex = m
                .texture_path
                .unwrap_or_else(|| panic!("pinestump{ind}: нет текстуры"));
            assert_eq!(
                tex.file_stem().and_then(|f| f.to_str()),
                Some("pinestump"),
                "вариант {ind} взял чужую текстуру {}",
                tex.display()
            );
        }
        // Габарит вариантов — таблица `nature-deposits.md` §3.7 (модельные
        // единицы, порядок осей OSM x/y/z): проверяем, что варианты не
        // перепутаны местами.
        let span = |ind: usize| {
            let m = importer::load_env(&dir, STUMP_SID, ind - 1).expect("меш");
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for v in &m.frames[0] {
                for k in 0..3 {
                    lo[k] = lo[k].min(v[k]);
                    hi[k] = hi[k].max(v[k]);
                }
            }
            [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]]
        };
        // Масштаб пня — ДЕРЕВА (0.475 у сосны), а не собственный 0.91: подмена
        // актёра `SetGameObjectActorNameByHandle` размер объекта не трогает
        // (`nature-deposits.md` §3.7). Числа обязаны различаться — иначе
        // проверять было бы нечего.
        let pine = importer::default_scale(&dir, importer::RACE_ENV, "pine").uniform();
        let own = importer::default_scale(&dir, importer::RACE_ENV, STUMP_SID).uniform();
        assert!((pine - 0.475).abs() < 1e-6, "сосна {pine}");
        assert!((own - 0.91).abs() < 1e-6, "пень {own}");
        assert!((span(1)[0] - 0.354).abs() < 0.01, "{:?}", span(1));
        assert!((span(2)[0] - 3.610).abs() < 0.01, "{:?}", span(2));
        assert!((span(3)[0] - 1.780).abs() < 0.01, "{:?}", span(3));
        assert!((span(4)[0] - 2.149).abs() < 0.01, "{:?}", span(4));
    }

    #[test]
    fn fallback_scale_uses_only_the_size_bits_and_respects_random_scale() {
        let mut scale = importer::ObjectScale {
            xyz: [0.384, 0.384, 0.288],
            random: true,
            min_factor: 0.925,
            max_factor: 1.075,
        };
        assert_eq!(fallback_scale(&scale, 0), Vec3::splat(0.925));
        assert_eq!(fallback_scale(&scale, u64::MAX), Vec3::splat(1.075));
        let h = env_hash(12.5, 21.75);
        let factor = fallback_scale(&scale, h);
        assert_eq!(factor, fallback_scale(&scale, env_hash(12.51, 21.75)));
        assert_eq!(factor, fallback_scale(&scale, h & (0xffff << 40)));
        assert_ne!(factor, fallback_scale(&scale, env_hash(12.5, 22.75)));
        // Все 16 бит масштаба до и после перехода к вектору должны
        // приводить к одной и той же геометрии на обоих путях.
        for bits in 0..=u16::MAX {
            let old = 0.925 + (1.075 - 0.925) * (f32::from(bits) / 65535.0);
            assert_eq!(
                fallback_scale(&scale, u64::from(bits) << 40),
                Vec3::splat(old)
            );
        }
        scale.random = false;
        assert_eq!(fallback_scale(&scale, h), Vec3::ONE);
    }

    /// N-C127 §4. Проверяем оба пути прогрева и готовые вершины с масштабом
    /// экземпляра. Повторный Z/X сжал бы подорожник по высоте до 0.5625 X.
    #[test]
    fn fallback_scale_applies_prop_axes_once_to_nodes_and_decor() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let art = data::patterns::art_index;
        let nodes = [
            (RES_WOOD, art("pine1"), 12.5, 21.75),
            (RES_STONE, art("stones"), 25.25, 11.5),
        ];
        let mut res = EnvRes::default();
        res.take_warm(warm_env(&nodes, &[art("plantain.3")], &dir));
        for (sid, xyz, range) in [
            ("pine", [0.475; 3], Some((0.95, 1.15))),
            ("stones", [0.329; 3], None),
            ("plantain3", [0.384, 0.384, 0.288], Some((0.925, 1.075))),
        ] {
            let scale = res.kinds[sid].scale;
            assert_eq!(scale.xyz, xyz, "{sid}");
            assert_eq!(scale.random, range.is_some(), "{sid}");
            let (lo, hi) = range.unwrap_or((1.0, 1.0));
            assert_eq!((scale.min_factor, scale.max_factor), (lo, hi), "{sid}");
            let model = importer::load_env(&dir, sid, 0).unwrap();
            let baked = parse_env_model(sid, 0, &dir, None, false).unwrap();
            let Some(bevy::mesh::VertexAttributeValues::Float32x3(vertices)) =
                baked.mesh.attribute(Mesh::ATTRIBUTE_POSITION)
            else {
                panic!("нет вершин {sid}");
            };
            assert_eq!(vertices.len(), model.frames[0].len());
            assert!(vertices.iter().any(|p| p[1] > 0.0), "{sid}");
            for h in [0, env_hash(12.5, 21.75), u64::MAX] {
                let jitter = fallback_scale(&scale, h);
                assert!((lo..=hi).contains(&jitter.x), "{sid}");
                let [sx, sy, sz] = xyz;
                for (&[x, y, z], &vertex) in model.frames[0].iter().zip(vertices) {
                    let expected = Vec3::new(-x * sx, z * sz, y * sy) * jitter.x;
                    assert_eq!(Vec3::from(vertex) * jitter, expected, "{sid}");
                }
            }
        }
    }

    /// Исходный X двух сосен с одинаковым art может лежать по разные
    /// стороны от вилки. N-K137 передаёт его для каждого экземпляра.
    #[test]
    fn pine_stamps_have_both_outliers_and_preserved_scales() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let samples = importer::pattern::load_patterns(&dir, &["plt1", "plt2", "plt5"]).unwrap();
        assert_eq!(samples.len(), 3);
        let scale = importer::default_scale(&dir, importer::RACE_ENV, "pine");
        let lo = scale.xyz[0] * scale.min_factor;
        let hi = scale.xyz[0] * scale.max_factor;
        let mid = scale.xyz[0] * ((scale.min_factor + scale.max_factor) / 2.);
        let db = spec_extractor::patternlib::read(&dir).unwrap();
        let mut seen = [false; 3];
        for sample in &samples {
            let stamp = db.stamps.iter().find(|s| s.name == sample.name).unwrap();
            for pine in sample.objects.iter().filter(|o| o.base == "pine1") {
                assert_eq!(pine.sid, "pine");
                let rec = stamp
                    .objects
                    .iter()
                    .find(|o| {
                        o.art == data::patterns::art_index("pine1")
                            && (o.x as f32 / 1000. - pine.pos[0]).abs() < 0.0011
                            && (o.z as f32 / 1000. - pine.pos[2]).abs() < 0.0011
                    })
                    .unwrap();
                assert!(rec.matrix.is_some());
                let (slot, low, high) = if pine.scale < lo {
                    (0, lo, mid)
                } else if pine.scale > hi {
                    (2, mid, hi)
                } else {
                    (1, pine.scale, pine.scale)
                };
                for (h, expected) in [(0, low), (u64::MAX, high)] {
                    let tf = stamp::place(Vec3::ZERO, rec.art, &scale, h, rec.matrix);
                    assert!((tf.scale.x * scale.xyz[0] - expected).abs() < 1e-6);
                }
                seen[slot] = true;
            }
        }
        assert_eq!(seen, [true; 3]);
    }

    /// Хэш стабилен по координатам и раздаёт все четыре варианта по полю.
    #[test]
    fn env_hash_stable_and_varied() {
        assert_eq!(env_hash(10.0, 20.0), env_hash(10.0, 20.0));
        // Дрожание меньше кванта (1/16) не меняет вариант.
        assert_eq!(env_hash(10.0, 20.0), env_hash(10.01, 20.0));
        // На поле 32×32 тайла встречаются все четыре варианта (разнообразие
        // леса), а не один — распределение, а не пара соседей (та могла бы
        // совпасть по модулю случайно).
        let mut seen = [false; 4];
        for tx in 0..32 {
            for ty in 0..32 {
                seen[env_hash(tx as f32, ty as f32) as usize % 4] = true;
            }
        }
        assert!(
            seen.iter().all(|&s| s),
            "не все варианты встретились: {seen:?}"
        );
    }

    /// Знаковый объём меша при обмотке ИЗ ФАЙЛА (та же формула нормали, что у
    /// [`importer::smooth_normals`]: `n = (b−a)×(c−a)`). У замкнутого тела он
    /// положителен ровно тогда, когда нормаль граней смотрит наружу, — это
    /// проверка знака, не зависящая ни от кадра, ни от формы объекта.
    fn signed_volume(positions: &[[f32; 3]], indices: &[u32]) -> f64 {
        let mut vol = 0.0f64;
        for t in indices.chunks_exact(3) {
            let p = |i: u32| {
                let q = positions[i as usize];
                [f64::from(q[0]), f64::from(q[1]), f64::from(q[2])]
            };
            let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
            vol += (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                + a[2] * (b[0] * c[1] - b[1] * c[0]))
                / 6.0;
        }
        vol
    }

    /// РАСТИТЕЛЬНОСТЬ ЖИВЁТ В ТОЙ ЖЕ КОНВЕНЦИИ ЗНАКА, ЧТО И КАМНИ.
    ///
    /// Кирпич N-C17a-4 развернул нормали окружения ([`env_normals`]) по
    /// замкнутым валунам, и оставался вопрос, относится ли это к кронам:
    /// мерило «наружу от центра тяжести» на высоком дереве вырождается —
    /// у `pine1` оно даёт 40 %, потому что центр тяжести лежит на стволе, а
    /// ветки торчат во все стороны. Мерены два независимых признака, оба
    /// говорят «обмотка та же»:
    ///
    /// 1. Знаковый объём при обмотке из файла ОТРИЦАТЕЛЕН у всех пород ровно
    ///    так же, как у камня: `pine1` −35.6, `fir1` −46.6, `burch1` −32.5,
    ///    `oak1` −170.0 против `stones3` −16.6 (модельные единицы). Значит
    ///    обмотка граней в `.osm` одна на всю поставку, а не своя у крон.
    /// 2. Нормали ВЕТОК (вершины дальше 0.35 радиуса кроны от оси ствола)
    ///    при сыром знаке смотрят В ЗЕМЛЮ: доля «вверх» у `fir1` и `spruce1`
    ///    0 %, у `pine1` 12 %, у `oak1` 12 %, у `burch1` 33 %. После разворота
    ///    те же доли — 100/100/88/88/67 %: хвоя и листья смотрят в небо.
    ///
    /// Цена ошибки здесь та же, что была у камня: диффуз класса —
    /// `max(dot(l, n), 0)` (`def.ppl.smx9.frag:16`, он же
    /// `tree.ppl.id6.frag:19`), и на вывернутой нормали крона осталась бы на
    /// одном амбиенте.
    #[test]
    fn vegetation_shares_the_winding_of_the_environment() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        // Камень в списке — контроль: на нём знак и разворачивали.
        for sid in [
            "pine1", "pine2", "fir1", "spruce1", "burch1", "oak1", "stones3",
        ] {
            let model = importer::load_env(&dir, sid, 0).expect("модель загрузилась");
            let positions: Vec<[f32; 3]> = model.frames[0]
                .iter()
                .map(|p| to_world(*p, model.scale.xyz))
                .collect();
            let vol = signed_volume(&positions, &model.indices);
            assert!(
                vol < 0.0,
                "{sid}: знаковый объём при обмотке файла {vol:.3} — обмотка .osm разошлась с поставкой, компенсатор env_normals больше не к месту"
            );
        }

        // Ветки смотрят в небо только после разворота.
        for sid in ["pine1", "fir1", "spruce1", "burch1", "oak1"] {
            let model = importer::load_env(&dir, sid, 0).expect("модель загрузилась");
            let positions: Vec<[f32; 3]> = model.frames[0]
                .iter()
                .map(|p| to_world(*p, model.scale.xyz))
                .collect();
            // Ось ствола — среднее по горизонтали: в наших осях это XZ, вверх
            // смотрит Y (`client::vat::to_bevy`).
            let n = positions.len() as f32;
            let (cx, cz) = positions
                .iter()
                .fold((0.0f32, 0.0f32), |a, p| (a.0 + p[0] / n, a.1 + p[2] / n));
            let radius = |p: &[f32; 3]| ((p[0] - cx).powi(2) + (p[2] - cz).powi(2)).sqrt();
            let rmax = positions.iter().map(radius).fold(0.0f32, f32::max);
            let branches: Vec<usize> = (0..positions.len())
                .filter(|&i| radius(&positions[i]) > 0.35 * rmax)
                .collect();
            assert!(branches.len() > 50, "{sid}: веток не нашлось");
            let up = |normals: &[[f32; 3]]| {
                branches.iter().filter(|&&i| normals[i][1] > 0.0).count() as f32
                    / branches.len() as f32
            };
            let raw = up(&importer::smooth_normals(&positions, &model.indices));
            let ours = up(&env_normals(&positions, &model.indices));
            assert!(
                raw < 0.4,
                "{sid}: сырая нормаль веток вдруг смотрит вверх у {raw:.3} вершин — обмотка .osm сменилась"
            );
            assert!(
                ours > 0.6,
                "{sid}: после разворота ветки смотрят вверх лишь у {ours:.3} вершин"
            );
        }
    }

    /// ЧЕМ ИМЕННО РИСУЕТ РАСТИТЕЛЬНОСТЬ ОРИГИНАЛ — цепочкой файлов игры, а не
    /// по аналогии с камнем.
    ///
    /// Цепочка на каждый объект штампа (`data::patterns::ENV_ART`):
    /// `data/objects/env/<объект>.prop` → `LODActorName` (у `pine1.prop:9`
    /// это `pine`) → `data/actors/env/<актор>.actor` → `refurl` первой строки
    /// (`pine.actor:1` → `ref/reftree.actor`) → `ShaderID`. Счёт по всей
    /// таблице (186 непустых записей): **135 объектов** приходят на
    /// `ref/reftree.actor:3` с `ShaderID = 6` — 71 `STAMP_WOOD` и 64
    /// `STAMP_DECOR`; остальные **51** — на `ref/refobj.actor:41` с
    /// `ShaderID = -1`, то есть класс `Default`: 33 `STAMP_STONE`, 14 «камней
    /// и рельефа в декоре» (`landstone*`, `smallstonessea*`,
    /// `terrainmesh1…4`) и четыре `STAMP_WOOD` — см. следующий абзац.
    ///
    /// ВИД РЕСУРСА НЕ РАВЕН ШЕЙДЕРНОМУ КЛАССУ. Вид (`STAMP_*`) оригинал
    /// считает по подстрокам ИМЕНИ: ветка
    /// `(StrExists(basename,'palm') and not 'palmsmall') or
    /// StrExists(basename,'desert')` даёт `restype := gc_resource_type_wood`
    /// (`data/scripts/env/env.inc/initial.inc:60`), и «деревом» из-за неё
    /// числятся куски пустынного рельефа `terrainmeshdesert1…4`. Класс же
    /// называет АКТОР, а актор у них общий с летними `terrainmesh1…4`
    /// (`terrainmeshdesert1.prop` → `LODActorName = terrainmesh1`) и приходит
    /// на `refobj.actor` — `Default`. Поэтому правила теста несимметричны:
    /// «камень не в классе id6» держится по всей таблице без исключений, а
    /// «дерево в классе id6» — с ровно четырьмя исключениями, выписанными
    /// литералом и сверенными с файлами игры, а не выведенными по имени:
    /// прочие пустынные породы (`desert1…5`, `palm`, `grassdesert*`,
    /// `palmsmall*`, `plantyellow*`, `plantainyellow`) как раз id6, а
    /// пустынный камень (`stonesdesert*`, `smallstonesdesert*`) — `Default`,
    /// как и летний. Подстрока `desert` в имени не решает ничего.
    ///
    /// Почему обе ветки честно рисует ОДИН наш шейдер
    /// (`render/fog_veil.wgsl`): на не-ATI дефолте класс id6 совпадает с
    /// `Default`, и это диффы файлов ЦЕЛИКОМ, а не сверка кусков.
    /// `tree.ppl.id6.frag` против `def.ppl.smx9.frag` расходится только
    /// объявлениями `VLUMIN_FACTOR`/`postProc`, четырьмя строками `lumcont`
    /// ВНУТРИ `if(vertexColor==1)` (`tree.ppl.id6.frag:22-30`) при
    /// тождественно нулевом юниформе (`FUN_0085ae2c` @ `0x0085ae2c`:
    /// `0x0085aeaf xor edx,edx` / `0x0085aeb1 mov [eax+0x68],edx`) и
    /// закомментированным отладочным блоком; `tree.ppl.id6.vert` против
    /// `def.ppl.sm.vert` — только блоком `#vendor_ifdef ATI` (`:17-20`), а мы
    /// берём не-ATI ветку. Множитель `VCOLOR_FACTOR 2.5` классу деревьев не
    /// принадлежит вовсе: он и в вершиннике `Default` (`def.ppl.sm.vert:1,
    /// 26`).
    ///
    /// Запись реестра: `Custom` (`shaders.lib:1094`) — СПИСОК, номер записи и
    /// есть `ShaderID`; седьмая запись `[*]` (`:1430`) даёт
    /// `tree.ppl.id6.vert` (`:1431`) и `tree.ppl.id6.frag` (`:1432`), а имена
    /// файлов всего списка сами несут номер (`pvl.sm.id0.vert` — `:1096`,
    /// `build.ppl.sm.id7.vert` — `:1458`).
    #[test]
    fn vegetation_objects_declare_the_tree_shader_class() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let actors = dir.join("data").join("actors");
        let objects = dir.join("data").join("objects");
        // `ShaderID` по цепочке `refurl`: своего нет — берётся у предка.
        fn shader_id(dir: &std::path::Path, path: &std::path::Path) -> Option<i32> {
            let mut path = path.to_path_buf();
            for _ in 0..8 {
                let text = std::fs::read_to_string(&path).ok()?;
                let own = text.lines().find_map(|line| {
                    let (key, value) = line.split_once('=')?;
                    key.trim().ends_with("ShaderID").then(|| value.trim())
                });
                if let Some(v) = own {
                    return v.parse().ok();
                }
                let raw = text.lines().next()?.split_once("refurl=")?.1;
                path = importer::text::resolve_game_path(dir, raw.split([';', '}']).next()?);
            }
            None
        }
        // Четыре породы, у которых вид ресурса «дерево» (`initial.inc:60`, см.
        // доккомментарий), а шейдерный класс — `Default`. Список закрытый:
        // проверяется в обе стороны, лишний или недостающий элемент — красный.
        // Пара «объект → актор» взята из `.prop` игры: актор общий с летним
        // рельефом, поэтому и класс у них рельефный.
        const WOOD_ON_TERRAIN_ACTOR: [(&str, &str); 4] = [
            ("terrainmeshdesert1", "terrainmesh1"),
            ("terrainmeshdesert2", "terrainmesh2"),
            ("terrainmeshdesert3", "terrainmesh3"),
            ("terrainmeshdesert4", "terrainmesh4"),
        ];
        let mut trees = 0usize;
        let mut plain = 0usize;
        let mut wood_outside_id6: Vec<(&str, String)> = Vec::new();
        for (name, prop, kind) in data::patterns::ENV_ART {
            if prop.is_empty() {
                continue;
            }
            let prop_path = importer::text::find_file(&objects, prop, "prop")
                .unwrap_or_else(|| panic!("{name}: нет объекта {prop}.prop"));
            let text = std::fs::read_to_string(&prop_path).expect("объект читается");
            let kv = importer::text::parse_kv(&text);
            let actor = importer::text::kv_get(&kv, "LODActorName")
                .unwrap_or_else(|| panic!("{prop}: нет LODActorName"));
            let actor_path = importer::text::find_file(&actors, actor, "actor")
                .unwrap_or_else(|| panic!("{prop}: нет актора {actor}.actor"));
            let id = shader_id(&dir, &actor_path)
                .unwrap_or_else(|| panic!("{prop}: ShaderID не нашёлся по цепочке refurl"));
            match id {
                6 => trees += 1,
                -1 => plain += 1,
                other => panic!("{prop}: незнакомый шейдерный класс {other}"),
            }
            if kind == data::patterns::STAMP_WOOD && id != 6 {
                wood_outside_id6.push((prop, actor.to_string()));
            }
            // Правило без исключений: камень оригинал рисует классом `Default`.
            if kind == data::patterns::STAMP_STONE {
                assert_eq!(id, -1, "{prop}: камень не в классе Default");
            }
        }
        // Вид ресурса «дерево» не влечёт класс id6: у пустынного рельефа актор
        // летнего рельефа. Сверка списком в обе стороны — и состав, и акторы.
        assert_eq!(
            wood_outside_id6
                .iter()
                .map(|(prop, actor)| (*prop, actor.as_str()))
                .collect::<Vec<_>>(),
            WOOD_ON_TERRAIN_ACTOR.to_vec(),
            "состав пород с видом STAMP_WOOD вне класса id6 разошёлся с файлами игры"
        );
        // Числа — из прогона по живым файлам игры: 186 непустых записей
        // `ENV_ART`, из них 135 на `reftree.actor` (71 STAMP_WOOD + 64
        // STAMP_DECOR) и 51 на `refobj.actor` (33 STAMP_STONE + 14 декора +
        // четыре `terrainmeshdesert*` выше).
        assert_eq!(trees, 135, "объектов класса id6 стало не 135");
        assert_eq!(plain, 51, "объектов класса Default стало не 51");
        // Класс называет актор растительности, `refobj.actor` — нет.
        let reftree = std::fs::read_to_string(actors.join("ref").join("reftree.actor"))
            .expect("reftree.actor читается");
        assert!(
            reftree.contains("ShaderLODList.List[0].ShaderID = 6"),
            "reftree.actor:3 больше не ставит ShaderID = 6"
        );
        let refobj = std::fs::read_to_string(actors.join("ref").join("refobj.actor"))
            .expect("refobj.actor читается");
        assert!(
            refobj.contains("ShaderID = -1"),
            "refobj.actor:41 больше не ставит ShaderID = -1"
        );
    }

    /// СВЕТ ДЕРЕВА — ПРОДУКТ ЕГО СОБСТВЕННОГО МАТЕРИАЛА, а не константа на всю
    /// растительность: породы расходятся по числам почти вдвое.
    ///
    /// - `pine1` своих переопределений не имеет и живёт на шаблоне
    ///   (`env.mat:242-244` → `refbase.mat:82-90`): A 0.25, D 0.78125;
    /// - `fir1` (`env.mat:2-9`) режет амбиент вдвое: A 0.125;
    /// - `burch1` (`env.mat:442-459`) режет и диффуз: A 0.25, D 0.25.
    ///
    /// Продукты считает [`crate::render::FogVeil::lit`] по палитре
    /// `colors.lib:24, 27-29`: `ambient = A·(1 + 140/255)`,
    /// `diffuse = D·240/255`. Потолок класса (`N·L = 1`) выходит разный:
    /// сосна 1.122, ель 0.929, берёза 0.622 — то самое, из-за чего кроны
    /// разных пород нельзя мерить одной планкой тона. Выключатель
    /// `light_specular.w = 1` означает «свет считается формулой оригинала»;
    /// без него материал остался бы на штатном PBR Bevy.
    #[test]
    fn tree_light_products_come_from_its_own_material() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let close = |a: f32, b: f32| (a - b).abs() < 1e-6;
        for (name, ambient, diffuse) in [
            ("pine1", 0.25f32, 0.78125f32),
            ("fir1", 0.125, 0.78125),
            ("burch1", 0.25, 0.25),
        ] {
            let mat = importer::text::find_material(&dir, name)
                .unwrap_or_else(|| panic!("материал {name}"));
            assert!(
                close(mat.front.ambient.r, ambient) && close(mat.front.diffuse.r, diffuse),
                "{name}: материал {}/{} вместо {ambient}/{diffuse}",
                mat.front.ambient.r,
                mat.front.diffuse.r
            );
            assert_eq!(mat.front.specular.r, 0.0, "{name}: блик деревьев нулевой");
            let lit = FogVeil::default().lit(&mat.front);
            assert!(
                close(lit.light_ambient.x, ambient * (1.0 + 140.0 / 255.0)),
                "{name}: амбиент {} не равен продукту A·(1 + LSAmbient)",
                lit.light_ambient.x
            );
            assert!(
                close(lit.light_diffuse.x, diffuse * (240.0 / 255.0)),
                "{name}: диффуз {} не равен продукту D·LSDiffuse",
                lit.light_diffuse.x
            );
            assert_eq!(
                lit.light_specular.w, 1.0,
                "{name}: выключатель света оригинала сброшен — материал уехал бы на PBR Bevy"
            );
        }
    }
}
