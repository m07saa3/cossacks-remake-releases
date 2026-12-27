//! Прогрев моделей построек ВНЕ ПОТОКА КАДРА (кирпич N-P21).
//!
//! Было: ассеты здания грузились синхронно, в том самом кадре, где они
//! впервые понадобились. Замер (`perf-plan.md` §10.6) на кадре появления
//! белого призрака — **66 мс**: анимированные дети 22.8, модель здания 21.0,
//! декаль основания 16.6. Это жалоба владельца «фриз первого кадра появления
//! тени здания после клика выбрать здание».
//!
//! Стало: как только панель крестьянина показала сетку построек, классы из
//! неё уходят в `AsyncComputeTaskPool` — там читаются `.osm`, декодируются
//! `.dds` и собираются меши. В кадре остаётся только `Assets::add`. Между
//! появлением сетки и кликом по иконке всегда лежит человеческое время, и
//! его хватает с запасом.
//!
//! **Синхронный путь никуда не делся.** Класс, до которого прогрев не дошёл
//! (захваченное здание чужой нации, вариация стены, стадия руины), грузится
//! как раньше — прямо в кадре. Прогрев не может дать дырку на экране: он
//! только успевает раньше.
//!
//! Разбор и заливка разведены на две половины, и обе половины общие с
//! синхронным путём: `parse_*` строит `Mesh`/`Image` без доступа к
//! хранилищам, `install_*` отдаёт их в `Assets`. `build_*` — это ровно
//! `install(parse(...))`, поэтому у прогрева и у загрузки в кадре не может
//! разъехаться поведение.
//!
//! Попутно чинится вторая мелочь: [`ImagePool`] декодирует один `.dds` ОДИН
//! раз на класс. У готового здания и всех четырёх стадий недостроя диффузка
//! одна и та же (`eurmil.dds`), а прежний код декодировал и заливал её на GPU
//! по разу на стадию — пять копий одной картинки и пять разных материалов в
//! кэше [`BuildingRes::mats`] вместо одного.

use super::*;
use bevy::tasks::{block_on, futures_lite::future, AsyncComputeTaskPool, Task};
use std::collections::hash_map::Entry;
use std::path::{Path, PathBuf};

/// Сколько классов разбирается вне потока кадра ОДНОВРЕМЕННО.
///
/// Не «сколько ядер»: разбор класса — чтение с диска вперемешку с
/// распаковкой, и рядом такие же задачи гоняет прогрев юнитов (N-P18).
const MAX_JOBS: usize = 2;

/// Сколько разобранных классов заливается в хранилища за кадр.
///
/// Один: заливка дешёвая (`Assets::add` — перенос вектора), но следом
/// рендер-мир везёт текстуры на GPU, и пачка из тридцати зданий разом дала бы
/// ровно тот спайк, ради снятия которого всё и затевалось.
const INSTALL_PER_FRAME: usize = 1;

/// Стадии, которые прогреваются у ВЫБРАННОГО класса: четыре стадии недостроя.
///
/// Готовое здание идёт отдельным полем (`body`), руины НЕ прогреваются: они
/// появляются от сноса, до которого от постройки проходят минуты, и держать
/// ради них ещё две текстуры на класс незачем.
const WARM_STAGES: [importer::BuildStage; 4] = [
    importer::BuildStage::Under(0),
    importer::BuildStage::Under(1),
    importer::BuildStage::Under(2),
    importer::BuildStage::Under(3),
];

// ---------------------------------------------------------------------------
// Сырые куски: то, что можно построить без доступа к хранилищам Bevy
// ---------------------------------------------------------------------------

/// Кусок здания до заливки: меш и ПУТЬ к его диффузке (сама картинка лежит в
/// [`ImagePool`] — у стадий она общая).
pub(super) struct RawPart {
    mesh: Mesh,
    scale: f32,
    texture: Option<TextureKey>,
    surface: BuildingSurface,
}

/// Стадия до заливки: корпус и необязательный довесок (леса/обломки).
pub(super) struct RawStage {
    body: RawPart,
    child: Option<RawPart>,
}

/// Анимированная деталь до заливки: меш на кадр цикла `idle`.
pub(super) struct RawAnim {
    frames: Vec<Mesh>,
    texture: Option<TextureKey>,
    surface: BuildingSurface,
}

/// Наземная декаль до заливки.
pub(super) struct RawDecal {
    mesh: Mesh,
    texture: TextureKey,
    offset: Vec2,
    angle: f32,
}

/// Один файл может использоваться и на модели, и на земле. У этих
/// изображений разные сэмплеры, поэтому хэндлы разделены.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum TextureKey {
    Model(PathBuf),
    Decal(PathBuf),
}

/// Декодированные диффузки класса: один `.dds` на путь и режим адресации.
#[derive(Default)]
pub(super) struct ImagePool {
    decoded: Vec<(TextureKey, Image)>,
    /// Папка игры, если карта ЗИМНЯЯ, иначе `None`. Зимой сезонная диффузка
    /// подменяется парой из `UseableWinterMaterials`: корпус `spacen` -> `spacenw`
    /// (`spacen.prop:16–18`), детализация `detail` -> `detailw`
    /// (`miscext.script:1589-1596`). Подмена стоит именно
    /// здесь для корпуса, стадий, довесков и деталей. Декаль берёт сезон из
    /// того же пула, но выбирает свой материал по ключу в `decals.lib`.
    winter_dir: Option<PathBuf>,
}

impl ImagePool {
    /// Пул под сезон карты.
    fn new(dir: &Path, winter: bool) -> Self {
        ImagePool {
            decoded: Vec::new(),
            winter_dir: winter.then(|| dir.to_path_buf()),
        }
    }

    /// Декодировать диффузку куска и вернуть ключ, по которому её найдёт
    /// заливка. `None` — текстуры у куска нет либо она не читается.
    fn decode(&mut self, path: Option<&PathBuf>, label: &str) -> Option<TextureKey> {
        let path = path?;
        let path = match self
            .winter_dir
            .as_deref()
            .and_then(|d| client::logic::season::winter_texture(d, path))
        {
            Some(w) => w,
            None => path.clone(),
        };
        self.decode_resolved(TextureKey::Model(path), label)
    }

    fn decode_resolved(&mut self, key: TextureKey, label: &str) -> Option<TextureKey> {
        if self.decoded.iter().any(|(k, _)| *k == key) {
            return Some(key);
        }
        let image = match &key {
            TextureKey::Model(path) => {
                use bevy::image::{ImageAddressMode, ImageSamplerDescriptor};
                let mut image = decode_texture(path, label)?;
                // refbuilding.mat:32–38, twBoth. Повтор после интерполяции
                // сохраняет производные UV и фильтрацию на границе периода.
                image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
                    address_mode_u: ImageAddressMode::Repeat,
                    address_mode_v: ImageAddressMode::Repeat,
                    ..ImageSamplerDescriptor::linear()
                });
                image
            }
            TextureKey::Decal(path) => decode_texture(path, label)?,
        };
        self.decoded.push((key.clone(), image));
        Some(key)
    }

    /// Отдать картинки в хранилище; дальше куски берут хэндлы по ключу.
    fn install(self, images: &mut Assets<Image>) -> Handles {
        Handles(
            self.decoded
                .into_iter()
                .map(|(p, img)| (p, images.add(img)))
                .collect(),
        )
    }
}

/// Залитые диффузки класса: ключ → хэндл.
pub(super) struct Handles(HashMap<TextureKey, Handle<Image>>);

impl Handles {
    fn get(&self, key: Option<&TextureKey>) -> Option<Handle<Image>> {
        self.0.get(key?).cloned()
    }
}

// ---------------------------------------------------------------------------
// Разбор (без хранилищ)
// ---------------------------------------------------------------------------

/// Кусок из импортированной модели: меш плюс декод её диффузки.
fn raw_part(model: &importer::UnitModel, label: &str, pool: &mut ImagePool) -> RawPart {
    RawPart {
        mesh: model_mesh(model),
        scale: model.scale.uniform(),
        texture: pool.decode(model.texture_path.as_ref(), label),
        surface: BuildingSurface::from_model(model),
    }
}

/// Имя объекта вариации: `eurswa_07` у сегмента стены, голый sid у остальных.
///
/// Номер всегда двузначный (`_misc_GetWallVariationByName`,
/// `misc.script:4062-4075`).
fn variation_sid(base: &str, variation: u8) -> String {
    if variation > 0 {
        format!("{base}_{variation:02}")
    } else {
        base.to_string()
    }
}

/// Готовое здание. Нет файла вариации — откат на голый sid: падать из-за
/// ассетов клиенту нельзя.
pub(super) fn parse_model(
    dir: &Path,
    base: &str,
    variation: u8,
    pool: &mut ImagePool,
) -> Option<RawPart> {
    let sid = variation_sid(base, variation);
    let model = importer::load_building(dir, &sid)
        .or_else(|e| {
            if variation > 0 {
                importer::load_building(dir, base)
            } else {
                Err(e)
            }
        })
        .map_err(|e| warn!("здание {sid}: модель не загрузилась ({e:#})"))
        .ok()?;
    Some(raw_part(&model, &sid, pool))
}

/// Стадия недостроя/руины: корпус и (если классу положен) довесок.
pub(super) fn parse_stage(
    dir: &Path,
    base: &str,
    variation: u8,
    stage: importer::BuildStage,
    want_child: bool,
    pool: &mut ImagePool,
) -> Option<RawStage> {
    let sid = variation_sid(base, variation);
    let model = importer::load_building_stage(dir, &sid, stage)
        .or_else(|e| {
            if variation > 0 {
                importer::load_building_stage(dir, base, stage)
            } else {
                Err(e)
            }
        })
        .map_err(|e| debug!("здание {sid}: стадия {stage:?} не загрузилась ({e:#})"))
        .ok()?;
    let body = raw_part(&model, &sid, pool);
    let child = want_child
        .then(|| importer::load_building_child(dir, &sid, stage).ok())
        .flatten()
        .map(|cm| raw_part(&cm, &sid, pool));
    Some(RawStage { body, child })
}

/// Детализация достроенного здания (`<actor>a.mesh`).
pub(super) fn parse_detail(dir: &Path, sid: &str, pool: &mut ImagePool) -> Option<RawPart> {
    let cm = importer::load_building_child(dir, sid, importer::BuildStage::Finished)
        .map_err(|e| debug!("здание {sid}: детализации нет ({e:#})"))
        .ok()?;
    Some(raw_part(&cm, sid, pool))
}

/// Анимированная деталь `<actor>anim`/`anim2`: меш на кадр цикла `idle`.
pub(super) fn parse_anim(
    dir: &Path,
    sid: &str,
    index: u8,
    pool: &mut ImagePool,
) -> Option<RawAnim> {
    let m = importer::load_building_anim(dir, sid, index).ok()?;
    // Кадры цикла `idle`: `.aaf` адресует их с единицы, диапазон включительный.
    let (first, last) = m
        .cycles
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case("idle"))
        .map(|c| (c.start as usize, c.end as usize))
        .unwrap_or((0, m.frames.len().saturating_sub(1)));
    let last = last.min(m.frames.len().saturating_sub(1));
    if m.frames.is_empty() || first > last {
        return None;
    }
    Some(anim_frames(&m, first..=last, m.scale.xyz, sid, pool))
}

fn anim_frames(
    m: &importer::UnitModel,
    range: std::ops::RangeInclusive<usize>,
    scale: [f32; 3],
    sid: &str,
    pool: &mut ImagePool,
) -> RawAnim {
    let mut frames = Vec::with_capacity(range.size_hint().0);
    for f in range {
        let positions: Vec<[f32; 3]> = m.frames[f].iter().map(|p| to_world(*p, scale)).collect();
        let normals = importer::smooth_normals(&positions, &m.indices);
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, m.uvs.clone());
        mesh.insert_indices(Indices::U32(m.indices.clone()));
        frames.push(mesh);
    }
    RawAnim {
        frames,
        texture: pool.decode(m.texture_path.as_ref(), sid),
        surface: BuildingSurface::from_model(m),
    }
}

pub(super) fn build_buoy(
    dir: &Path,
    winter: bool,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
) -> Option<buoy::BuoyAssets> {
    let model = importer::load_model(dir, importer::RACE_MISC, detail::BUOY).ok()?;
    let motion = buoy::Motion::load(dir, &model)?;
    let mut pool = ImagePool::new(dir, winter);
    let raw = raw_part(&model, detail::BUOY, &mut pool);
    let body = install_body(raw, &pool.install(images), meshes);
    Some(buoy::BuoyAssets { body, motion })
}

pub(super) fn build_door(
    dir: &Path,
    sid: &str,
    winter: bool,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
) -> Option<door::DoorAssets> {
    let m = importer::load_building(dir, sid).ok()?;
    let clips = door::Clips::from_model(&m)?;
    let mut pool = ImagePool::new(dir, winter);
    // Локальный масштаб 1 (building.inc/initial.inc:302–305). Масштаб
    // корпуса применяется к створке в door::spawn через Transform.
    let raw = anim_frames(&m, 0..=m.frames.len() - 1, [1.0; 3], sid, &mut pool);
    let anim = install_anim(raw, &pool.install(images), meshes);
    Some(door::DoorAssets { clips, anim })
}

/// Наземная декаль. Выбор материала до поиска DDS важен и летом:
/// `algacad` ссылается на `turacad` (`terrain/decals/decals.lib:847–850`).
/// Путь уже сезонный, второй раз через таблицу моделей .prop его не ведём.
pub(super) fn parse_decal(dir: &Path, sid: &str, pool: &mut ImagePool) -> Option<RawDecal> {
    let def = importer::decal::load_seasonal_decal(dir, sid, pool.winter_dir.is_some())?;
    let size = def.quad_size(importer::default_scale(dir, importer::RACE_BUILDINGS, sid).uniform());
    let key = pool.decode_resolved(TextureKey::Decal(def.texture?), &def.name)?;
    Some(RawDecal {
        mesh: decal_mesh(size),
        texture: key,
        offset: Vec2::new(def.offx, def.offy),
        angle: def.angle.to_radians(),
    })
}

// ---------------------------------------------------------------------------
// Заливка в хранилища
// ---------------------------------------------------------------------------

fn install_body(raw: RawPart, h: &Handles, meshes: &mut Assets<Mesh>) -> BuildingAssets {
    BuildingAssets {
        mesh: meshes.add(raw.mesh),
        scale: raw.scale,
        texture: h.get(raw.texture.as_ref()),
        surface: raw.surface,
    }
}

fn install_child(raw: RawPart, h: &Handles, meshes: &mut Assets<Mesh>) -> ChildAssets {
    ChildAssets {
        mesh: meshes.add(raw.mesh),
        texture: h.get(raw.texture.as_ref()),
        surface: raw.surface,
    }
}

fn install_stage(raw: RawStage, h: &Handles, meshes: &mut Assets<Mesh>) -> StageAssets {
    StageAssets {
        body: install_body(raw.body, h, meshes),
        child: raw.child.map(|c| install_child(c, h, meshes)),
    }
}

fn install_anim(raw: RawAnim, h: &Handles, meshes: &mut Assets<Mesh>) -> AnimAssets {
    AnimAssets {
        frames: raw.frames.into_iter().map(|m| meshes.add(m)).collect(),
        texture: h.get(raw.texture.as_ref()),
        surface: raw.surface,
    }
}

fn install_decal(
    raw: RawDecal,
    h: &Handles,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) -> Option<DecalAssets> {
    let texture = h.get(Some(&raw.texture))?;
    Some(DecalAssets {
        mesh: meshes.add(raw.mesh),
        material: materials.add(decal_material(texture)),
        offset: raw.offset,
        angle: raw.angle,
    })
}

/// Материал наземной декали — общий у прогрева и у синхронного пути.
pub(super) fn decal_material(texture: Handle<Image>) -> StandardMaterial {
    StandardMaterial {
        base_color: Color::WHITE,
        base_color_texture: Some(texture),
        alpha_mode: AlphaMode::Blend,
        perceptual_roughness: 1.0,
        metallic: 0.0,
        reflectance: 0.0,
        double_sided: true,
        cull_mode: None,
        ..default()
    }
}

// ---------------------------------------------------------------------------
// Синхронный путь: install(parse(...)) — тот же код, что у прогрева
// ---------------------------------------------------------------------------

/// Ассеты готового здания одним куском (зовётся из [`mesh::model`]).
pub(super) fn build_now_model(
    dir: &Path,
    base: &str,
    variation: u8,
    winter: bool,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
) -> Option<BuildingAssets> {
    let mut pool = ImagePool::new(dir, winter);
    let raw = parse_model(dir, base, variation, &mut pool)?;
    let h = pool.install(images);
    Some(install_body(raw, &h, meshes))
}

/// Ассеты стадии одним куском (зовётся из [`parts::build_stage_model`]).
#[allow(clippy::too_many_arguments)] // хранилища Bevy передаются по одному
pub(super) fn build_now_stage(
    dir: &Path,
    base: &str,
    variation: u8,
    stage: importer::BuildStage,
    want_child: bool,
    winter: bool,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
) -> Option<StageAssets> {
    let mut pool = ImagePool::new(dir, winter);
    let raw = parse_stage(dir, base, variation, stage, want_child, &mut pool)?;
    let h = pool.install(images);
    Some(install_stage(raw, &h, meshes))
}

/// Детализация достроенного здания одним куском.
pub(super) fn build_now_detail(
    dir: &Path,
    sid: &str,
    winter: bool,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
) -> Option<ChildAssets> {
    let mut pool = ImagePool::new(dir, winter);
    let raw = parse_detail(dir, sid, &mut pool)?;
    let h = pool.install(images);
    Some(install_child(raw, &h, meshes))
}

/// Анимированная деталь одним куском.
pub(super) fn build_now_anim(
    dir: &Path,
    sid: &str,
    index: u8,
    winter: bool,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
) -> Option<AnimAssets> {
    let mut pool = ImagePool::new(dir, winter);
    let raw = parse_anim(dir, sid, index, &mut pool)?;
    let h = pool.install(images);
    Some(install_anim(raw, &h, meshes))
}

/// Синхронный путь использует тот же выбор материала, что и прогрев.
pub(super) fn build_now_decal(
    dir: &Path,
    sid: &str,
    winter: bool,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
    materials: &mut Assets<StandardMaterial>,
) -> Option<DecalAssets> {
    let mut pool = ImagePool::new(dir, winter);
    let raw = parse_decal(dir, sid, &mut pool)?;
    let h = pool.install(images);
    install_decal(raw, &h, meshes, materials)
}

// ---------------------------------------------------------------------------
// Конвейер прогрева
// ---------------------------------------------------------------------------

/// Класс, разобранный вне потока кадра. `None` в поле — «проверено, нет
/// такого куска»: отрицательный ответ тоже кладётся в кэш, иначе синхронный
/// путь будет искать пропавший файл заново на каждом кадре.
struct Warmed {
    class: u16,
    /// Имя объекта — только для строки лога.
    sid: String,
    /// Разбирался ли набор призрака (иначе в задаче только стадии).
    light: bool,
    want_child: bool,
    pool: ImagePool,
    body: Option<RawPart>,
    detail: Option<RawPart>,
    stages: Vec<(importer::BuildStage, Option<RawStage>)>,
    anims: Vec<(u8, Option<RawAnim>)>,
    decal: Option<RawDecal>,
}

/// Заказ на разбор одного класса.
///
/// Два круга, а не один: НАБОР ПРИЗРАКА (корпус, декаль, анимированные дети,
/// детализация) нужен всей палитре — по нему игрок водит призраком, ещё не
/// решив, что строить. СТАДИИ НЕДОСТРОЯ нужны одному классу, который он уже
/// выбрал, и читать по четыре файла стадий на каждое здание палитры незачем.
///
/// Честная оговорка: ПАМЯТЬ этот раздел почти не экономит — замер дал 2769 МБ
/// против 2771 МБ. Диффузка у стадий та же, что у готового здания, и
/// [`ImagePool`] отдаёт её одним экземпляром; вес держат текстуры (2048² BC3,
/// 5.6 МБ файл, по четыре на класс), а не меши стадий. Раздел экономит РАБОТУ
/// разбора, а не мегабайты. Сами 550 МБ на палитру — отдельный долг, см.
/// `perf-plan.md` §10.7.
#[derive(Clone, Copy)]
struct Job {
    class: u16,
    /// Набор призрака: корпус, детализация, дети, декаль.
    light: bool,
    /// Стадии недостроя.
    stages: bool,
}

/// Состояние конвейера прогрева (живёт в [`BuildingRes`]).
#[derive(Default)]
pub(super) struct Warm {
    /// Классы, у которых уже заказан набор призрака.
    seen: Vec<u16>,
    /// Классы, у которых уже заказаны стадии недостроя.
    seen_stages: Vec<u16>,
    /// Очередь на разбор; выбранный игроком класс становится в голову.
    queue: std::collections::VecDeque<Job>,
    jobs: Vec<Task<Box<Warmed>>>,
    /// Сколько классов уже залито — для строки итога, когда очередь пуста.
    installed: usize,
    /// Итог уже напечатан (очередь может опустеть и наполниться снова, когда
    /// игрок выделит крестьянина другой нации).
    reported: bool,
}

impl Warm {
    /// Набор призрака для класса палитры — в хвост очереди.
    fn want_ghost(&mut self, class: u16) {
        if self.seen.contains(&class) {
            return;
        }
        self.seen.push(class);
        self.reported = false;
        self.queue.push_back(Job {
            class,
            light: true,
            stages: false,
        });
    }

    /// Выбранный игроком класс — в ГОЛОВУ очереди и со стадиями: призрак
    /// поедет за курсором в ближайшие миллисекунды, а следом встанет
    /// фундамент. Набор призрака заказывается только если его ещё не было.
    fn want_picked(&mut self, class: u16) {
        if self.seen_stages.contains(&class) {
            return;
        }
        self.seen_stages.push(class);
        let light = !self.seen.contains(&class);
        if light {
            self.seen.push(class);
        }
        self.reported = false;
        self.queue.push_front(Job {
            class,
            light,
            stages: true,
        });
    }
}

/// Разбор одного класса целиком — тело задачи `AsyncComputeTaskPool`.
fn warm_class(job: Job, sid: String, dir: PathBuf, want_child: bool, winter: bool) -> Box<Warmed> {
    let Job {
        class,
        light,
        stages: with_stages,
    } = job;
    let mut pool = ImagePool::new(&dir, winter);
    let body = light
        .then(|| parse_model(&dir, &sid, 0, &mut pool))
        .flatten();
    let detail = (light && want_child)
        .then(|| parse_detail(&dir, &sid, &mut pool))
        .flatten();
    let stages: Vec<(importer::BuildStage, Option<RawStage>)> = if with_stages {
        WARM_STAGES
            .iter()
            .map(|st| (*st, parse_stage(&dir, &sid, 0, *st, want_child, &mut pool)))
            .collect()
    } else {
        Vec::new()
    };
    let anims = if light {
        (0..detail::MAX_ANIM_CHILDREN)
            .map(|i| (i, parse_anim(&dir, &sid, i, &mut pool)))
            .collect()
    } else {
        Vec::new()
    };
    let decal = light.then(|| parse_decal(&dir, &sid, &mut pool)).flatten();
    Box::new(Warmed {
        class,
        sid,
        light,
        want_child,
        pool,
        body,
        detail,
        stages,
        anims,
        decal,
    })
}

/// Прогрев моделей построек: заказ по палитре крестьянина, разбор вне кадра,
/// заливка по [`INSTALL_PER_FRAME`] классов за кадр.
pub fn warm_buildings(
    panel: Res<crate::unitpanel::PanelRes>,
    net: Res<NetRes>,
    game_dir: Res<GameDirRes>,
    mut res: ResMut<BuildingRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let Some(dir) = game_dir.0.clone() else {
        return;
    };
    let Some(world) = net.world() else {
        return;
    };

    // 1. Заказ. Выбранный класс — в голову очереди: по нему призрак поедет
    //    за курсором в ближайшие миллисекунды.
    let picked = panel.placing.or(panel.wall.as_ref().map(|w| w.class));
    if let Some(c) = picked {
        res.warm.want_picked(c);
    }
    for class in panel.buildable() {
        res.warm.want_ghost(class);
    }

    // 2. Разбор. Задача берёт с собой только строки — ни мира, ни хранилищ.
    while res.warm.jobs.len() < MAX_JOBS {
        let Some(job) = res.warm.queue.pop_front() else {
            break;
        };
        let Some(bc) = world.building_classes.get(job.class as usize) else {
            continue;
        };
        let (sid, want_child) = (bc.sid.clone(), construct::has_child(bc.is_wall(), bc.bgate));
        let dir = dir.clone();
        // Сезон карты: зимой пул подменит сезонные диффузки (`detail` ->
        // `detailw`) — задача уезжает в другой поток, флаг едет с ней.
        let winter = world.map_options().winter();
        let task = AsyncComputeTaskPool::get()
            .spawn(async move { warm_class(job, sid, dir, want_child, winter) });
        res.warm.jobs.push(task);
    }

    // 3. Заливка готовых. По одному классу за кадр — за нами рендер-мир,
    //    который повезёт текстуры на GPU.
    // Опрашивать задачу ДВАЖДЫ нельзя: `poll_once` ЗАБИРАЕТ результат, и
    // второй опрос вернёт `None`. Поэтому опрос ровно один, и его значение
    // сразу уходит в заливку.
    let mut installed = 0usize;
    let mut i = 0;
    while i < res.warm.jobs.len() && installed < INSTALL_PER_FRAME {
        let Some(w) = block_on(future::poll_once(&mut res.warm.jobs[i])) else {
            i += 1;
            continue;
        };
        // Задача уже отдала результат — снимаем её пустую оболочку.
        drop(res.warm.jobs.remove(i));
        debug!("прогрев модели постройки: {}", w.sid);
        install_warmed(*w, &mut res, &mut meshes, &mut images, &mut materials);
        res.warm.installed += 1;
        installed += 1;
    }

    // Очередь пуста и работ нет — палитра прогрета целиком. Строка нужна
    // затем же, зачем строки прогрева юнитов: по ней видно, ДОШЁЛ ли прогрев
    // до класса, на котором игрок увидел рывок.
    if !res.warm.reported && res.warm.queue.is_empty() && res.warm.jobs.is_empty() {
        res.warm.reported = true;
        info!(
            "прогрев моделей построек: классов {} (палитра готова)",
            res.warm.installed
        );
    }
}

/// Разложить разобранный класс по кэшам. Ключ, который синхронный путь уже
/// занял, НЕ переписывается: иначе в хранилищах завелась бы вторая копия того
/// же меша, а в [`BuildingRes::mats`] — второй материал на ту же текстуру.
fn install_warmed(
    w: Warmed,
    res: &mut BuildingRes,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
    materials: &mut Assets<StandardMaterial>,
) {
    let class = w.class;
    let h = w.pool.install(images);
    if w.light {
        if let Entry::Vacant(e) = res.models.entry((class, 0)) {
            e.insert(w.body.map(|r| install_body(r, &h, meshes)));
        }
        if w.want_child {
            if let Entry::Vacant(e) = res.details.entry(class) {
                e.insert(w.detail.map(|r| install_child(r, &h, meshes)));
            }
        }
        if let Entry::Vacant(e) = res.decals.entry(class) {
            e.insert(
                w.decal
                    .and_then(|r| install_decal(r, &h, meshes, materials)),
            );
        }
    }
    for (stage, raw) in w.stages {
        if let Entry::Vacant(e) = res.stage_models.entry((class, 0, stage)) {
            e.insert(raw.map(|r| install_stage(r, &h, meshes)));
        }
    }
    if w.light {
        for (index, raw) in w.anims {
            if let Entry::Vacant(e) = res.anims.entry((class, index)) {
                e.insert(raw.map(|r| install_anim(r, &h, meshes)));
            }
        }
    }
}

#[cfg(test)]
mod seasonal_decals;

#[cfg(test)]
mod texture_sampling;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_meshes_cover_mill_forge_and_shared_mine_clip() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let mut pool = ImagePool::new(&dir, false);
        let mut clip = |sid, slot, len| {
            let raw = parse_anim(&dir, sid, slot, &mut pool).unwrap();
            assert_eq!(raw.frames.len(), len, "{sid}");
            let positions: Vec<_> = raw
                .frames
                .iter()
                .map(|m| {
                    let bevy::mesh::VertexAttributeValues::Float32x3(verts) =
                        m.attribute(Mesh::ATTRIBUTE_POSITION).unwrap()
                    else {
                        panic!("{sid}")
                    };
                    verts.clone()
                })
                .collect();
            assert!(positions.iter().any(|v| *v != positions[0]), "{sid}");
            positions
        };
        // Скелет eurmilanim.oss и морф rusblaanim.osm (оба .actor:6).
        // Границы из одноимённых .aaf:3, без нулевого кадра модели.
        for (sid, last) in [("eurmil", 249), ("rusbla", 99)] {
            let frames = clip(sid, 0, last);
            let model = importer::load_building_anim(&dir, sid, 0).unwrap();
            for i in [1, last] {
                let expected: Vec<_> = model.frames[i]
                    .iter()
                    .map(|p| to_world(*p, model.scale.xyz))
                    .collect();
                assert_eq!(frames[i - 1], expected);
            }
        }
        // euriroanim.prop:9 и eurcoaanim2.prop:9 → eurgolanim.aaf:3.
        let gold = clip("eurgol", 0, 56);
        assert_eq!(gold, clip("euriro", 0, 56));
        assert_eq!(gold, clip("eurcoa", 1, 56));
    }

    #[test]
    fn mine_detail_light_survives_upload_separately_from_the_body() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let mut pool = ImagePool::new(&dir, false);
        let model = importer::load_building(&dir, "eurgol").unwrap();
        let body = raw_part(&model, "eurgol", &mut pool);
        let child = parse_detail(&dir, "eurgol", &mut pool).unwrap();
        let handles = pool.install(&mut Assets::default());
        let mut meshes = Assets::default();
        let body = install_body(body, &handles, &mut meshes);
        let child = install_child(child, &handles, &mut meshes);
        // buildings.mat:53–56,537–540 → refbuilding.mat и refbase.mat:82–90.
        // Постоянный и направленный свет палитры 0 из colors.lib:24,27–28.
        for (surface, a, d) in [
            (body.surface, 0.15686, 0.64314),
            (child.surface, 0.25, 0.78125),
        ] {
            let light = surface.tint(0).building_light;
            assert!(light[0].abs_diff_eq(Vec3::splat(a * (1.0 + 140.0 / 255.0)).extend(1.0), 1e-6));
            assert!(light[1].abs_diff_eq(Vec3::splat(d * (240.0 / 255.0)).extend(1.0), 1e-6));
            assert_eq!(surface.ghost(0).building_light, light);
        }
        assert!(body.surface.team_mask);
        assert!(!child.surface.team_mask);
    }

    #[test]
    fn tint_cache_separates_light_even_on_the_same_texture() {
        let mut res = BuildingRes::default();
        let mut materials = Assets::default();
        let base = BuildingSurface {
            team_mask: true,
            light: None,
        };
        let other = BuildingSurface {
            light: Some([[0; 3]; 2]),
            ..base
        };
        let mut get = |s| tinted(&mut res, &mut materials, None, s, 0);
        let first = get(base);
        let second = get(other);
        assert_ne!(first, second);
        assert_eq!(second, get(other));
        assert_eq!(
            materials.get(&first).unwrap().extension.building_light[0].w,
            0.0
        );
        assert_eq!(
            materials.get(&second).unwrap().extension.building_light[0].w,
            1.0
        );
    }

    /// Пул декодирует один путь ОДИН раз: у готового здания и четырёх стадий
    /// недостроя диффузка общая, и без пула она уезжала на GPU пять раз.
    #[test]
    fn image_pool_decodes_a_path_once() {
        let mut pool = ImagePool::default();
        // Файла нет — декод не удаётся, и в пуле не остаётся ничего: пул не
        // должен запоминать неудачу как удачу.
        let miss = PathBuf::from("нет-такого.dds");
        assert!(pool.decode(Some(&miss), "тест").is_none());
        assert!(pool.decoded.is_empty());
        // Подставляем декодированную картинку руками — дальше проверяем, что
        // второй запрос того же пути не заводит второй записи.
        let key = TextureKey::Model(miss.clone());
        pool.decoded.push((key.clone(), Image::default()));
        assert_eq!(pool.decode(Some(&miss), "тест"), Some(key));
        assert_eq!(pool.decoded.len(), 1);
    }

    /// Зимний пул подменяет ДИФФУЗКУ сезонного материала и только его:
    /// детализация достроенного здания зимой берёт `detailw` вместо `detail`
    /// (`miscext.script:1589-1596`), а материал без сезонной пары
    /// остаётся собой. Это единственное место, где подмена случается у
    /// зданий, поэтому проверяется она прямо на пуле.
    #[test]
    fn winter_pool_swaps_only_the_seasonal_diffuse() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let detail =
            importer::text::find_material_texture(&dir, "detail").expect("материал detail");
        let mut winter = ImagePool::new(&dir, true);
        let got = winter
            .decode(Some(&detail), "detail")
            .expect("зимняя деталь");
        assert!(matches!(got, TextureKey::Model(path) if path.ends_with("detailw.dds")));
        // Летний пул той же картинки не трогает.
        let mut summer = ImagePool::new(&dir, false);
        assert_eq!(
            summer.decode(Some(&detail), "detail"),
            Some(TextureKey::Model(detail))
        );
        // Для eurbar сезонной пары нет.
        if let Some(body) = importer::text::find_material_texture(&dir, "eurbar") {
            let mut w2 = ImagePool::new(&dir, true);
            assert_eq!(
                w2.decode(Some(&body), "eurbar"),
                Some(TextureKey::Model(body))
            );
        }
    }

    /// Очередь прогрева не заказывает класс дважды, а выбранный игроком
    /// класс встаёт в голову — призрак поедет по нему первым.
    #[test]
    fn picked_class_jumps_the_queue() {
        let mut warm = Warm::default();
        warm.want_ghost(7);
        warm.want_ghost(9);
        warm.want_ghost(7); // повтор — второго заказа нет
        warm.want_picked(42); // выбран игроком: в голову и со стадиями
        let q: Vec<(u16, bool, bool)> = warm
            .queue
            .iter()
            .map(|j| (j.class, j.light, j.stages))
            .collect();
        assert_eq!(q, [(42, true, true), (7, true, false), (9, true, false)]);
        assert_eq!(warm.seen.len(), 3);
    }

    /// Класс, уже прогретый набором призрака, при выборе доедет ТОЛЬКО за
    /// стадиями: корпус, декаль и дети у него уже в кэше.
    #[test]
    fn picking_a_warm_class_asks_only_for_stages() {
        let mut warm = Warm::default();
        warm.want_ghost(5);
        warm.queue.clear();
        warm.want_picked(5);
        let j = warm.queue.front().copied().expect("заказ поставлен");
        assert_eq!((j.class, j.light, j.stages), (5, false, true));
        // Повторный выбор того же класса второго заказа не делает.
        warm.want_picked(5);
        assert_eq!(warm.queue.len(), 1);
    }
}
