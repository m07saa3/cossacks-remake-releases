//! Импорт ассетов из Steam-копии игрока в локальный кэш (веха M0).
//!
//! Источники (форматы задокументированы в `FORMAT.md` рядом с крейтом):
//! - `.oss` — скелетные модели юнитов (бинд-поза + кости по кадрам);
//! - `.osm` — вершинно-анимированные модели (вариант Quake II MD2, магия IDP2 v8);
//! - `.actor` / `.prop` / `.mat` — текст с refurl-наследованием;
//! - `.aaf` — текстовые библиотеки анимационных циклов;
//! - `.dds` — стандартные текстуры (DXT1/DXT5).
//!
//! Выход — [`UnitModel`]: запечённые кадры вершин + uv + индексы, готовые к
//! рендеру. Кэш — `<корень репо>/asset-cache/*.model.bin` (bincode, не коммитится).
//!
//! float здесь разрешён: importer не входит в детерминированное ядро.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};

pub mod acl;
pub mod actor;
pub mod bmp;
pub mod brush;
pub mod cursor;
pub mod decal;
pub mod editor;
pub mod font;
pub mod gsclang;
pub mod hud;
pub mod osm;
pub mod oss;
pub mod pattern;
pub mod snd;
pub mod terrain;
pub mod text;
mod tlf;

pub use tlf::{load_transforms, TransformFrame};

/// Треугольник исходной модели: индексы вершин и текстурных координат по углам.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tri {
    pub v: [u32; 3],
    pub st: [u32; 3],
}

/// Анимационный цикл из `.aaf`: кадры `start..=end` (нумерация с нуля).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnimCycle {
    pub name: String,
    pub start: u32,
    pub end: u32,
    /// Тип из файла (в файлах игры — `morph`).
    pub kind: String,
}

/// Итог массового импорта библиотек циклов игры (см. [`load_all_anim_cycles`]).
#[derive(Debug, Clone, Default)]
pub struct AnimLibraries {
    /// Имя файла без расширения (`pikeman`, `pfxexplcannon1`) → циклы в
    /// порядке файла. Имя, а не путь: именно по имени библиотеку ищут
    /// `.prop` (`FrameAnimationCyclesLibName`) и наш фолбэк в
    /// [`load_model_uncached_full`].
    pub libs: std::collections::BTreeMap<String, Vec<AnimCycle>>,
    /// Файлы, которые разобрать не удалось: путь и причина. Обход не
    /// прерывается — отказ одного файла не должен прятать остальные.
    pub failed: Vec<(PathBuf, String)>,
}

/// Массовый импорт всех библиотек циклов: `data/animations/aaf/**/*.aaf`
/// (в Steam-копии 246 файлов: 194 в корне + 52 в `aaf/pfx`, 1434 цикла).
///
/// Обход рекурсивный, порядок детерминированный (пути сортируются, ключи —
/// `BTreeMap`). Одноимённых файлов в разных подпапках в игре нет; если
/// появятся — победит последний по отсортированному пути.
pub fn load_all_anim_cycles(game_dir: &Path) -> AnimLibraries {
    let root = game_dir.join("data").join("animations").join("aaf");
    let mut files = Vec::new();
    text::collect_files(&root, "aaf", &mut files);
    files.sort();
    let mut out = AnimLibraries::default();
    for path in files {
        let name = match path.file_stem().and_then(|s| s.to_str()) {
            Some(s) => s.to_ascii_lowercase(),
            None => {
                out.failed
                    .push((path.clone(), "имя файла не в UTF-8".into()));
                continue;
            }
        };
        match fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| text::parse_aaf(&text).map_err(|e| format!("{e:#}")))
        {
            Ok(cycles) => {
                out.libs.insert(name, cycles);
            }
            Err(why) => out.failed.push((path, why)),
        }
    }
    out
}

/// Масштаб объекта из `scaleproperty` его `.prop`
/// (`docs/spec/model-scale.md` §3.1): сырая вершина `.osm`/`.oss` умножается
/// на [`Self::xyz`] и получает МИРОВОЙ размер, где 1 единица = 1 тайл = 2 м.
///
/// Оси — модельные (игровые), z вверх; у восьми `plantain*` и парома `ferry`
/// значение анизотропно, поэтому это вектор, а не число (§5.3).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ObjectScale {
    /// `DefaultScale.X/Y/Z`.
    pub xyz: [f32; 3],
    /// `RandomScale`: движок домножает объект на случайный множитель из вилки
    /// один раз при создании (237 объектов `env/` и 2 `misc/`, §3.4).
    pub random: bool,
    /// `MinScaleFactor` / `MaxScaleFactor` — границы этого множителя.
    pub min_factor: f32,
    pub max_factor: f32,
}

impl Default for ObjectScale {
    /// Секции `scaleproperty` нет во ВСЕЙ цепочке `refurl` — так устроены
    /// только `refproj.prop` и `refenvdecor.prop` (снаряды и декор
    /// масштабируются родителем, §2.1). Единица — «своего масштаба нет».
    fn default() -> Self {
        ObjectScale {
            xyz: [1.0; 3],
            random: false,
            min_factor: 1.0,
            max_factor: 1.0,
        }
    }
}

/// Свойства разрешённой секции .mat этой части модели, включая наследование.
/// Одно изображение DDS не определяет ни маску, ни освещение, ни отсечение.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MaterialProperties {
    pub front: text::FaceProperties,
    pub back: text::FaceProperties,
    pub face_culling: text::FaceCulling,
    pub blending: text::BlendingMode,
    pub no_lighting: bool,
    pub ignore_fog: bool,
}

impl From<&text::MaterialInfo> for MaterialProperties {
    fn from(info: &text::MaterialInfo) -> Self {
        Self {
            front: info.front,
            back: info.back,
            face_culling: info.face_culling,
            blending: info.blending,
            no_lighting: info.no_lighting,
            ignore_fog: info.ignore_fog,
        }
    }
}

impl ObjectScale {
    /// Изотропный масштаб (все 1285 `.prop` игры, кроме `ferry` и восьми
    /// `plantain*`): X.
    pub fn uniform(&self) -> f32 {
        self.xyz[0]
    }
}

/// Модель юнита, готовая к рендеру: вершины продублированы по парам
/// (позиция, uv), поэтому `frames[f].len() == uvs.len()`, а `indices` —
/// обычный треугольный список. UV уже в конвенции Bevy/wgpu (v отражена:
/// в файлах GSC v растёт вверх, здесь — вниз). Координаты модели — как в игре
/// (z — вверх) и СЫРЫЕ: мировой размер даёт [`Self::scale`], рендерер сам
/// поворачивает в свой базис.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnitModel {
    pub sid: String,
    /// Откуда пришла геометрия (`.oss` или `.osm`).
    pub mesh_path: PathBuf,
    /// `scaleproperty.DefaultScale` объекта: модель → мир (тайлы).
    pub scale: ObjectScale,
    /// Диффузная текстура (None — материал не найден).
    pub texture_path: Option<PathBuf>,
    /// `textureformat = tfRGBA` у материала: альфа диффузки — маска покраски
    /// в цвет игрока ([`text::MaterialInfo::team_mask`],
    /// `docs/spec/player-color.md` §5.1). У лесов, обломков, сетей, декора
    /// сценариев и инструмента крестьянина стоит `tfDefault` — они не красятся.
    pub team_mask: bool,
    /// None означает отсутствие секции, а не нулевой блик у известного материала.
    pub material: Option<MaterialProperties>,
    /// Кадров в секунду (в `.oss` записано, для `.osm` — то же значение 30).
    pub fps: u32,
    pub cycles: Vec<AnimCycle>,
    /// frames[кадр][вершина] — позиции.
    pub frames: Vec<Vec<[f32; 3]>>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    /// Запечённые пер-вершинные цвета: по одному RGBA на РЕНДЕР-вершину
    /// (`colors.len() == uvs.len()`), дубли пары (позиция, uv) получают цвет
    /// своей исходной вершины. `None` — меш их не несёт, и это норма.
    ///
    /// Носителей в игре 101, все — `.osm` из `data/actors/env` (деревья,
    /// кусты, трава); перепись — `osm::tests::real_color_tail_census`,
    /// формат хвоста — [`osm::OsmModel::colors`]. Альфа всюду 1.0, а RGB — не
    /// просто яркость: у 95142 вершин из 98196 три компоненты равны, но у
    /// 3054 расходятся, у 1514 из них разброс ≥ 0.05 вплоть до 0.3018
    /// (`env/spruce2.osm` в. 331 = 0.9648/0.9200/0.6631). Чтобы сохранить
    /// оттенки пустынных кустов и ели, храним все четыре канала без изменений.
    /// В штатном режиме шейдер деревьев пропускает умножение на RGB × 2.5,
    /// поскольку `vertexColor = 0` (`tree.pvl.id6.vert:1,31–34`,
    /// `docs/spec/tree-id6-shaders.md` §8).
    #[serde(default)]
    pub colors: Option<Vec<[f32; 4]>>,
}

impl UnitModel {
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    pub fn vertex_count(&self) -> usize {
        self.uvs.len()
    }
}

/// Кандидаты на папку игры по умолчанию.
pub const DEFAULT_GAME_DIRS: &[&str] = &[
    r"D:\SteamLibrary\steamapps\common\Cossacks 3",
    r"C:\SteamLibrary\steamapps\common\Cossacks 3",
    r"C:\Program Files (x86)\Steam\steamapps\common\Cossacks 3",
];

fn is_game_dir(p: &Path) -> bool {
    p.join("data").join("actors").is_dir()
}

/// Папка игры: явный параметр → переменная `COSSACKS3_DIR` → стандартные пути.
pub fn find_game_dir(explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(p) = explicit {
        ensure!(
            is_game_dir(p),
            "в {} нет data\\actors — это не папка Cossacks 3",
            p.display()
        );
        return Ok(p.to_path_buf());
    }
    if let Ok(env) = std::env::var("COSSACKS3_DIR") {
        let p = PathBuf::from(&env);
        if is_game_dir(&p) {
            return Ok(p);
        }
    }
    for cand in DEFAULT_GAME_DIRS {
        let p = PathBuf::from(cand);
        if is_game_dir(&p) {
            return Ok(p);
        }
    }
    bail!("папка Cossacks 3 не найдена (задайте параметром или через COSSACKS3_DIR)")
}

// v2: исправлена раскладка кадров .oss (bone-major); v3: кватернион .oss
// применяется обратным (сопряжённая конвенция) — кэши v1/v2 запечены неверно;
// v4: выбор варианта/LOD меша через `actor` (заглушки LOD0 больше не берутся),
// refurl-цепочка `.prop` (алжирские здания), материал детей — из родителя.
// v5: у модели появился `team_mask` (`textureformat = tfRGBA` материала) —
// признак «альфа диффузки это маска цвета игрока».
// v6: у модели появился `scale` (`scaleproperty.DefaultScale` из `.prop`) —
// клиент больше не масштабирует всё одной константой (`docs/spec/model-scale.md`).
// Публична: производные кэши (VAT-бейк клиента) включают её в свой ключ,
// чтобы протухать вместе с кэшем моделей.
// v7: разбор `.aaf` перестал считать циклом закомментированную строку
// (`//"attack2",630,679` у шести гренадёров) и сверяет число циклов с
// объявленным — состав `cycles` у моделей изменился (N-K16a).
// v8: у модели появилось поле `colors` — запечённые вершинные цвета хвоста
// `.osm` (N-K44); старый кэш их не содержит.
// v9: свойства .mat каждой части и назначенный родителем материал в ключе (N-C119).
pub const CACHE_VERSION: u32 = 9;

/// Каталог кэша — один на всех ([`data::cache_dir`]): корень воркспейса вверх
/// от рабочего каталога, иначе папка рядом с `.exe`, иначе рабочий каталог.
pub fn cache_dir() -> PathBuf {
    data::cache_dir()
}

/// Папка `data/objects/<race>` — раса объекта в терминах оригинала
/// (`gc_racename_units` / `gc_racename_buildings`).
pub const RACE_UNITS: &str = "units";
pub const RACE_BUILDINGS: &str = "buildings";
/// Служебные объекты: маркеры приказов, флажки, эффекты
/// (`data/objects/misc/*.prop`).
pub const RACE_MISC: &str = "misc";
/// Объекты окружения: деревья, камни, залежи (`data/objects/env/*.prop`).
pub const RACE_ENV: &str = "env";

/// Объект окружения конкретным СОЧЕТАНИЕМ меша и материала.
///
/// # Меш разыгрывается ТОЛЬКО при `RandomMeshName = True`
///
/// Флаг `actorproperty.RandomMeshName` поднят у 58 из 354 `env/*.prop` (плюс
/// два `misc/pfx/debris_*`); у остальных 296 он снят — явным `False` у 282 и
/// умолчанием шаблона у 14 (`ref/refenv.prop:128` и `ref/refmountain.prop:105`,
/// обе строки — `RandomMeshName = False`). Движок ставит индекс варианта
/// тремя шагами (`asset-cache/re/pseudo/cossacks.c:485554`, `FUN_007c5368`):
/// индекс 0 → поиск по имени `DefaultMeshName` (индекс НЕ меняется, если
/// имени в актёре нет) → и лишь при поднятом флаге случайный индекс среди
/// разрешённых `UseableMeshes`. Поэтому `pine4.prop:10-11`
/// (`DefaultMeshName = pine4.mesh`, `RandomMeshName = False`) — всегда
/// `pine4.mesh`, хотя актёр `pine` несёт четыре варианта: 241 из 296
/// объектов делят актёра с соседями и различаются РОВНО этой строкой
/// (`rocksea1..6.prop` — шесть объектов на один актёр `rocksea`).
///
/// Маска `UseableMeshes` в счёт не идёт: ни один из 354 `env/*.prop` не
/// гасит в ней ни одной записи (проход по файлам игры), так что разрешены
/// все варианты и случайный индекс движка — это `Random(число вариантов)`.
///
/// Где розыгрыш включён, случайность у нас недопустима (рассинхрон между
/// узлами клиента), поэтому вариант приходит извне — клиент считает его
/// хэшем от координат объекта: лес разнообразен, но одинаков на всех машинах
/// (`docs/spec/object-direction.md` §3.7). Залежь (`minegold`/`mineiron`/
/// `minecoal`) — один меш, `variant` игнорируется по модулю.
///
/// **Розыгрышей ДВА, и они независимы**: рядом с `RandomMeshName` стоит
/// `RandomMaterialName = True` со своим списком `UseableMaterials`
/// (`pine.prop:27-32` — три материала на четыре меша). Связи «меш i →
/// материал i» в данных нет: списки всех четырёх слотов сосны одинаковы
/// (`pine.prop:29-31, 48-50, 66-68, 84-86`), а объект `pine4.prop` с
/// единственным мешем `pine4.mesh` носит те же `pine1..pine3`
/// (`pine4.prop:26-31`) — материала `pine4` в игре нет вовсе
/// (`materials/env/env.mat:242-250`).
///
/// Поэтому `variant` — сквозной номер сочетания в смешанной системе счисления
/// (младший разряд — меш, старший — материал): `меш = variant % мешей`,
/// `материал = variant / мешей`. Число сочетаний отдаёт [`env_variants`];
/// клиент берёт его же по модулю от хэша координат, так что оба разряда
/// остаются чистой функцией места и не едут синхронно. При снятом
/// `RandomMeshName` мешевый разряд схлопывается в единицу, и `variant`
/// целиком уходит материалу.
pub fn load_env(game_dir: &Path, sid: &str, variant: usize) -> Result<UnitModel> {
    let pick = env_pick(game_dir, sid)?;
    let EnvPick {
        prop,
        actor_name,
        actor_path,
        actor_flat,
        items,
        random_mesh,
        base_slot,
        meshes,
        default_mesh,
        default_material,
    } = pick;
    let actors_root = game_dir.join("data").join("actors");
    let actor_path = actor_path
        .with_context(|| format!("{actor_name}.actor не найден под {}", actors_root.display()))?;

    // Младший разряд сочетания — вариант меша, и он есть ТОЛЬКО при поднятом
    // `RandomMeshName`; иначе слот один и тот же — `DefaultMeshName`.
    // Актёр без `ActorList` — плоский путь (залежи: один меш без вариантов).
    let mesh_slot = if random_mesh {
        variant % meshes
    } else {
        base_slot
    };
    let mesh_path = if items.is_empty() {
        actor::select_mesh(game_dir, &actor_flat, default_mesh.as_deref())
            .with_context(|| format!("в {} не выбран меш для {sid}", actor_path.display()))?
    } else {
        let item = &items[mesh_slot];
        let lod = actor::best_lod(game_dir, item)
            .with_context(|| format!("у варианта {} нет LOD", item.name))?;
        text::resolve_game_path(game_dir, &lod.mesh_rel)
    };

    // Старший разряд — вариант материала: список слота СВОЕГО меша, а сколько
    // их — по опорному слоту (см. [`env_material_variants`]). Без розыгрыша
    // меша оба слота — один и тот же.
    let names = env_slot_materials(&prop, mesh_slot);
    let material_variant = (variant / meshes) % env_slot_materials(&prop, base_slot).len().max(1);
    // Текстура: разыгранный материал → базовый из `.prop` → по sid.
    let material = names
        .get(material_variant % names.len().max(1))
        .and_then(|n| text::find_material(game_dir, n))
        .or_else(|| {
            default_material
                .as_deref()
                .and_then(|m| text::find_material(game_dir, m))
        })
        .or_else(|| text::find_material(game_dir, sid));
    let (texture_path, team_mask, material) = split_material(material);

    let (frames, uvs, indices, fps, colors) = load_mesh_geometry(&mesh_path)?;
    Ok(UnitModel {
        sid: sid.to_string(),
        mesh_path,
        scale: scale_from_flat(&prop),
        texture_path,
        team_mask,
        material,
        fps,
        cycles: Vec::new(),
        frames,
        uvs,
        indices,
        colors,
    })
}

/// Материалы одного слота `materialproperty.Mesh[i]` объекта окружения —
/// список, из которого движок тянет `RandomMaterialName`.
///
/// Слот нумеруется ВАРИАНТОМ МЕША: у морского камня шесть слотов и у каждого
/// свой материал (`rocksea1.prop:35, 60, 84` → `rocksea1/2/3` на шесть мешей),
/// а у сосны все четыре слота несут один и тот же список
/// (`pine.prop:29-31, 48-50, 66-68, 84-86`). Слот без собственных ключей
/// наследует нулевой (`{refkey=materialproperty.Mesh[0]}`, `field.prop:78`) —
/// здесь это откат к слоту 0.
///
/// `RandomMaterialName = False` — розыгрыша нет, материал один
/// (`field.prop:48`: семь имён в списке, но берётся `DefaultMaterialName =
/// field`, потому что стадию роста ставит скрипт). Повторы в списке сняты:
/// у пня три записи `pinestump` (`pinestump.prop:29-31`), розыгрыш по ним
/// даёт один и тот же материал. Среди РАЗЫГРЫВАЕМЫХ списков (там, где
/// `RandomMaterialName = True`) неравных повторов нет — проход по 354
/// `env/*.prop`, — так что снятие повторов не искажает вероятностей. Список
/// с неравными повторами в игре ровно один — `field.prop:49-57` (`field1` и
/// `field2` по два раза, тот же список во всех трёх слотах), и розыгрыш у
/// него выключен.
fn env_slot_materials(prop: &[(String, String)], slot: usize) -> Vec<String> {
    let value = |key: String| {
        prop.iter()
            .find(|(k, v)| *k == key && !v.is_empty())
            .map(|(_, v)| v.clone())
    };
    let base = format!("materialproperty.mesh[{slot}]");
    let default = value(format!("{base}.defaultmaterialname"))
        .or_else(|| value("materialproperty.mesh[0].defaultmaterialname".to_string()));
    let random = value(format!("{base}.randommaterialname"))
        .or_else(|| value("materialproperty.mesh[0].randommaterialname".to_string()))
        .is_some_and(|v| v.eq_ignore_ascii_case("True"));
    if !random {
        return default.into_iter().collect();
    }
    let mut names: Vec<String> = Vec::new();
    for prefix in [base.as_str(), "materialproperty.mesh[0]"] {
        for i in 0.. {
            let Some(name) = value(format!("{prefix}.useablematerials[{i}]")) else {
                break;
            };
            if !names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
                names.push(name);
            }
        }
        if !names.is_empty() {
            break;
        }
    }
    if names.is_empty() {
        return default.into_iter().collect();
    }
    names
}

/// Разобранный объект окружения: что у него разыгрывается, а что взято
/// намертво. Одно место разбора на [`load_env`], [`env_mesh_only_variants`] и
/// [`env_material_variants`] — иначе счётчик вариантов и сам выбор разъедутся.
struct EnvPick {
    /// Плоский `.prop` с развёрнутым файловым `refurl`.
    prop: Vec<(String, String)>,
    /// `LODActorName` (при пустом — sid объекта).
    actor_name: String,
    /// Путь к `<actor_name>.actor`; None — актёра в игре нет.
    actor_path: Option<PathBuf>,
    /// Плоский вид актёра (пуст, если файла нет).
    actor_flat: Vec<(String, String)>,
    /// `ActorList.Items[*]` в порядке индекса; индексы у всех 354 `env/*.prop`
    /// сплошные от нуля, поэтому позиция в векторе равна номеру слота.
    items: Vec<actor::ActorItem>,
    /// `actorproperty.RandomMeshName = True` — розыгрыш меша включён.
    random_mesh: bool,
    /// Опорный слот: 0 при розыгрыше (радикс материала считается по нулевому),
    /// иначе индекс варианта `DefaultMeshName`.
    base_slot: usize,
    /// Сколько значений даёт мешевый разряд: `items.len()` при розыгрыше, 1 без.
    meshes: usize,
    default_mesh: Option<String>,
    default_material: Option<String>,
}

/// Разбор `env/<sid>.prop` и его актёра. Ошибка одна — самого `.prop` нет;
/// отсутствие актёра не ошибка здесь (счётчикам вариантов хватает `.prop`),
/// на нём спотыкается только [`load_env`].
fn env_pick(game_dir: &Path, sid: &str) -> Result<EnvPick> {
    let prop_path = find_prop(game_dir, RACE_ENV, sid)
        .with_context(|| format!("нет env/{sid}.prop — объект {sid} не найден"))?;
    let prop = actor::flatten_prop_with_refurl(game_dir, &prop_path);
    let actor_name = actor::get(&prop, "LODActorName").unwrap_or(sid).to_string();
    let default_mesh = actor::get(&prop, "DefaultMeshName").map(str::to_string);
    let default_material = actor::get(&prop, "DefaultMaterialName").map(str::to_string);
    // Флаг берётся ТОЧНЫМ путём, а не суффиксом: `RandomMeshName` носят и
    // дети `autochildrenproperty` (своя структура, `cossacks.c:555458`), и
    // суффиксный поиск мог бы поймать чужой.
    let random_mesh = prop
        .iter()
        .find(|(k, _)| k == "actorproperty.randommeshname")
        .is_some_and(|(_, v)| v.trim().eq_ignore_ascii_case("True"));

    let actors_root = game_dir.join("data").join("actors");
    let actor_path = text::find_file(&actors_root, &actor_name, "actor");
    let actor_flat = actor_path
        .as_deref()
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|t| actor::flatten(&t))
        .unwrap_or_default();
    let items = actor::actor_items(&actor_flat);

    // Без розыгрыша слот один и навсегда: движок ставит 0, потом ищет вариант
    // по имени `DefaultMeshName` и оставляет 0, если имени в актёре нет
    // (`cossacks.c:485554`). Такой промах в игре ровно один — `chamomile2.prop`
    // просит `chamomile3.mesh`, а у актёра `chamomile` варианта два.
    let base_slot = if random_mesh {
        0
    } else {
        default_mesh
            .as_deref()
            .and_then(|w| items.iter().position(|it| it.name.eq_ignore_ascii_case(w)))
            .unwrap_or(0)
    };
    let meshes = if random_mesh { items.len().max(1) } else { 1 };

    Ok(EnvPick {
        prop,
        actor_name,
        actor_path,
        actor_flat,
        items,
        random_mesh,
        base_slot,
        meshes,
        default_mesh,
        default_material,
    })
}

/// Число вариантов МАТЕРИАЛА объекта окружения — длина `UseableMaterials`
/// опорного слота без повторов (`pine.prop:29-31` → 3), 1 при
/// `RandomMaterialName = False` либо пустом списке.
///
/// Опорный слот при розыгрыше меша — нулевой: у всех 58 объектов с
/// `RandomMeshName = True` списки слотов совпадают (проход по `env/*.prop`).
/// Расходятся они у шести `rocksea*.prop` (шесть мешей на три материала,
/// `rocksea1.prop:32, 58, 82`), но там розыгрыш меша снят, слот один —
/// тот, что назван `DefaultMeshName`, — и берётся именно он.
pub fn env_material_variants(game_dir: &Path, sid: &str) -> usize {
    let Ok(pick) = env_pick(game_dir, sid) else {
        return 1;
    };
    env_slot_materials(&pick.prop, pick.base_slot).len().max(1)
}

/// Число вариантов меша объекта окружения — сколько значений может дать
/// `RandomMeshName`. **1, если флаг снят** (296 из 354 `env/*.prop`): движок
/// тогда берёт `DefaultMeshName` и никакого разброса нет, см. [`load_env`].
/// 1 и у актёра без `ActorList` (залежи).
pub fn env_mesh_only_variants(game_dir: &Path, sid: &str) -> usize {
    env_pick(game_dir, sid).map(|p| p.meshes).unwrap_or(1)
}

/// Сколько РАЗЫГРЫВАЕМЫХ сочетаний у объекта окружения: меш × материал
/// (сосна 4 × 3 = 12, берёза 6 × 3 = 18, пень 4 × 1 = 4; `pine4` — 1 × 3 = 3,
/// потому что меш у него закреплён). Нужно клиенту, чтобы свести хэш
/// координат к номеру сочетания ДО кэширования (иначе каждый узел завёл бы
/// свой кэш); разбирает номер обратно [`load_env`].
pub fn env_variants(game_dir: &Path, sid: &str) -> usize {
    let Ok(pick) = env_pick(game_dir, sid) else {
        return 1;
    };
    pick.meshes * env_slot_materials(&pick.prop, pick.base_slot).len().max(1)
}

/// Прежнее имя [`env_variants`]: до кирпича N-K42 вариантов было ровно
/// столько, сколько мешей. Оставлено, чтобы не править `crates/client` в
/// обороте, где он занят другим исполнителем; новый код зовёт `env_variants`.
pub fn env_mesh_variants(game_dir: &Path, sid: &str) -> usize {
    env_variants(game_dir, sid)
}

/// `scaleproperty` объекта из его `.prop` с разворотом `refurl`-цепочки:
/// у 218 из 225 юнитов своей секции нет, и значение приходит из шаблона
/// (`ref/refunit.prop` → 0.5, `ref/refunithorse.prop` → 0.5375,
/// `ref/refbuilding.prop` → 0.375). Обе формы записи (`DefaultScale.X = …` и
/// `DefaultScale : struct.begin / X = …`) после [`actor::flatten`] дают один и
/// тот же путь `scaleproperty.defaultscale.x`
/// (`docs/spec/model-scale.md` §3.2).
pub fn default_scale(game_dir: &Path, race: &str, sid: &str) -> ObjectScale {
    find_prop(game_dir, race, sid)
        .map(|p| actor::flatten_prop_with_refurl(game_dir, &p))
        .map(|flat| scale_from_flat(&flat))
        .unwrap_or_default()
}

/// Разбор `scaleproperty` из УЖЕ развёрнутого плоского вида `.prop`
/// (чистая функция — на ней тесты). Путь берётся точный, а не по суффиксу:
/// «первое, что кончается на `.defaultscale.x`» рано или поздно поймает чужой
/// ключ.
pub fn scale_from_flat(flat: &[(String, String)]) -> ObjectScale {
    let num = |key: &str| {
        flat.iter()
            .find(|(k, _)| k == key)
            .and_then(|(_, v)| v.trim().parse::<f32>().ok())
    };
    let axis = |c: char| num(&format!("scaleproperty.defaultscale.{c}"));
    let mut out = ObjectScale::default();
    // Хотя бы один компонент есть — секция найдена; недостающие берут X
    // (в файлах игры такого нет, но «половина вектора» не должна давать 1).
    if let Some(x) = axis('x') {
        out.xyz = [x, axis('y').unwrap_or(x), axis('z').unwrap_or(x)];
    }
    out.random = flat
        .iter()
        .find(|(k, _)| k == "scaleproperty.randomscale")
        .is_some_and(|(_, v)| v.trim().eq_ignore_ascii_case("true"));
    out.min_factor = num("scaleproperty.minscalefactor").unwrap_or(1.0);
    out.max_factor = num("scaleproperty.maxscalefactor").unwrap_or(1.0);
    out
}

/// Габарит и разворот объекта из `.prop` — то, из чего мировой HUD оригинала
/// считает полоску здоровья (`showhud.inc:91-111`).
///
/// Значения — В ТАЙЛАХ и **не** множатся на `DefaultScale`: у зданий он
/// 0.43…0.55 (масштаб меша), а AABB задан отдельно
/// (`docs/spec/worldhud.md`, §4.3).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PropShape {
    /// `CustomBoundingAABBMin.X/Y/Z` в осях игры (z — вверх).
    pub aabb_min: [f32; 3],
    /// `CustomBoundingAABBMax.X/Y/Z`.
    pub aabb_max: [f32; 3],
    /// `DefaultRollAngle`, градусы (нет ключа — 0).
    pub roll_deg: f32,
    /// AABB взят из самого `.prop`, а не из умолчания шаблона.
    pub aabb_custom: bool,
}

/// Дефолтный AABB шаблона зданий — куб ±0.5
/// (`data/objects/ref/refbuilding.prop:85-94`).
pub const REF_AABB_HALF: f32 = 0.5;

impl Default for PropShape {
    fn default() -> Self {
        PropShape {
            aabb_min: [-REF_AABB_HALF; 3],
            aabb_max: [REF_AABB_HALF; 3],
            roll_deg: 0.0,
            aabb_custom: false,
        }
    }
}

/// Габарит объекта из его `.prop` (без кэша: файл маленький, вызывающий
/// держит свою таблицу по классу).
///
/// refurl-цепочки не разворачиваются (см. `text.rs`): у зданий все шесть
/// ключей `CustomBoundingAABB*` лежат прямо в файле объекта, а если их нет —
/// действует умолчание шаблона [`REF_AABB_HALF`].
pub fn load_shape(game_dir: &Path, race: &str, sid: &str) -> Result<PropShape> {
    let path = game_dir
        .join("data")
        .join("objects")
        .join(race)
        .join(format!("{sid}.prop"));
    let text = fs::read_to_string(&path)
        .with_context(|| format!("нет {} — объект {sid} не найден", path.display()))?;
    Ok(shape_from_prop(&text))
}

/// Разбор габарита из текста `.prop` (чистая функция — на ней тесты).
pub fn shape_from_prop(text: &str) -> PropShape {
    let kv = text::parse_kv(text);
    let num = |key: &str| text::kv_get(&kv, key).and_then(|v| v.trim().parse::<f32>().ok());
    let axis = |prefix: &str| {
        let x = num(&format!("{prefix}.X"));
        let y = num(&format!("{prefix}.Y"));
        let z = num(&format!("{prefix}.Z"));
        match (x, y, z) {
            (Some(x), Some(y), Some(z)) => Some([x, y, z]),
            _ => None,
        }
    };
    let mut shape = PropShape {
        roll_deg: num("DefaultRollAngle").unwrap_or(0.0),
        ..PropShape::default()
    };
    if let (Some(lo), Some(hi)) = (axis("CustomBoundingAABBMin"), axis("CustomBoundingAABBMax")) {
        shape.aabb_min = lo;
        shape.aabb_max = hi;
        shape.aabb_custom = true;
    }
    shape
}

/// Загрузка юнита с кэшем: второй запуск читает bincode из `asset-cache/`.
pub fn load_unit(game_dir: &Path, sid: &str) -> Result<UnitModel> {
    load_model(game_dir, RACE_UNITS, sid)
}

/// Загрузка здания с кэшем (`data/objects/buildings/<sid>.prop`).
pub fn load_building(game_dir: &Path, sid: &str) -> Result<UnitModel> {
    load_model(game_dir, RACE_BUILDINGS, sid)
}

/// Визуальный ВАРИАНТ здания: недострой, руины или готовое.
///
/// Кодирует три семейства мешей актёра здания
/// (`docs/spec/world-effects.md` §3.1–3.2): стадии стройки `<actor>1..4`,
/// руины `<actor>_death1/2` и готовое `<actor>` без суффикса. По какому
/// прогрессу выбирается стадия, решает вызывающий: правило клиента —
/// `client::logic::construct::body_stage` (у стены стадий две, порог 0.5,
/// `ontagstates.inc:242-248` — там `stage` 1-based).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BuildStage {
    /// Недострой, стадия 0..3 (`floor(build_progress*4)`): меш `<actor>{s+1}`.
    Under(u8),
    /// Готовое здание: меш `<actor>` без суффикса.
    Finished,
    /// Руины, стадия 0..1 (`_death1`, затем `_death2`): меш `<actor>_death{s+1}`.
    Ruin(u8),
}

impl BuildStage {
    /// Суффикс имени варианта в `ActorList` (`""` = готовое здание).
    fn suffix(self) -> String {
        match self {
            BuildStage::Finished => String::new(),
            BuildStage::Under(s) => format!("{}", s + 1),
            BuildStage::Ruin(s) => format!("_death{}", s + 1),
        }
    }

    /// Материал ребёнка-довеска для этого варианта
    /// (`building.inc/ontagstates.inc`): недострой — леса `scaffold`, готовое —
    /// детализация `detail`, руины — обломки `debris`.
    ///
    /// Букву `w` зимой скрипт приписывает ТОЛЬКО `detail`
    /// (`building.inc/ontagstates.inc:119-121`, то же в
    /// `miscext.script:1591-1593`); леса и обломки назначаются безусловно
    /// (`:257` и `:286`). Зимние `scaffoldw`/`debrisw` в `buildings.mat`
    /// есть и перечислены в `UseableWinterMaterials` 156 довесков
    /// `buildings/attach` из 226 (`attach/ausbara.prop:27`), но включает их движковый
    /// `UseSeasonMaterial` из `.prop`, а не вызывающий: сам подставлять `w`
    /// лесам и обломкам нельзя (`revision-props-vs-importer.md` §18.4).
    ///
    /// Знаменатель 226 — это довески `<actor>a.prop` (156 с `scaffoldw` + 70
    /// без). Всего в каталоге 290 `.prop`, но остальные 64 — анимационные
    /// `*anim*.prop` и створки ворот/дверей (`eur_gates*`, `*door*`,
    /// `eurporb`): у них другой механизм (§18.5), и `scaffoldw` нет ни у
    /// одного из них (пересчитано по `objects/buildings/attach/`).
    pub fn child_material(self) -> &'static str {
        match self {
            BuildStage::Under(_) => "scaffold",
            BuildStage::Finished => "detail",
            BuildStage::Ruin(_) => "debris",
        }
    }

    /// Тот же материал, но с «пасхальным» исключением оригинала: у ГОТОВЫХ
    /// рынков `eurmar`/`rusmar` деталь получает материал `eurmara`, а не
    /// `detail` (`building.inc/ontagstates.inc:122-124`, комментарий там —
    /// `// easter material`). Сравнивается имя актёра здания
    /// (`LODActorName`, оно же основа `actor+'.mesh'` строки 93), а не sid:
    /// в `.prop` рынков `LODActorName = eurmar`/`rusmar`
    /// (`objects/buildings/eurmar.prop:10`, `rusmar.prop:10`).
    ///
    /// Исключение действует ТОЛЬКО у готового: леса недостроя (строка 257) и
    /// обломки руин (286) назначаются безусловно. Зимнюю форму оно тоже
    /// съедает — присваивание идёт ПОСЛЕ `material+'w'` (120-124), так что
    /// `eurmaraw` не бывает.
    ///
    /// Метод возвращает имя `eurmara`, хотя такой секции в `.mat` нет.
    /// При загрузке детали [`load_building_child`] отбрасывает конечную
    /// `a` и берёт текстуру `eurmar.dds` для обоих рынков (N-I2).
    pub fn child_material_for_actor(self, lod_actor: &str) -> &'static str {
        let easter = matches!(self, BuildStage::Finished)
            && ["eurmar", "rusmar"]
                .iter()
                .any(|a| lod_actor.eq_ignore_ascii_case(a));
        if easter {
            "eurmara"
        } else {
            self.child_material()
        }
    }
}

/// Меш КОРПУСА визуального варианта здания (стадия стройки/руины/готовое).
///
/// Материал корпуса — `DefaultMaterialName` из `.prop` (текстура здания), как
/// у готового. Отсутствие варианта в актёре — ошибка (у части зданий стадий
/// нет; вызывающий откатывается на готовый меш). Без кэша: клиент кэширует
/// готовые Bevy-ассеты по классу+стадии, повторного разбора нет.
pub fn load_building_stage(game_dir: &Path, sid: &str, stage: BuildStage) -> Result<UnitModel> {
    variant_model(game_dir, sid, stage, false)
}

/// Меш РЕБЁНКА-довеска варианта здания: леса недостроя, обломки руин или
/// детализация готового — из attach-актёра `<actor>a`
/// (`data/actors/**/attach/<actor>a.actor`). Материал выбирается по правилу
/// оригинала от СТАДИИ и имени актёра ([`BuildStage::child_material_for_actor`]
/// — там же исключение `eurmara` у рынков); отсутствие довеска — ошибка (не у
/// всех зданий он есть).
pub fn load_building_child(game_dir: &Path, sid: &str, stage: BuildStage) -> Result<UnitModel> {
    variant_model(game_dir, sid, stage, true)
}

/// sid АНИМИРОВАННОГО ребёнка здания: `<LODActorName>anim` (index 0) и
/// `<LODActorName>anim2` (index 1).
///
/// Когда их добавляют (кирпич N-K61, п. 2): при ЗАВЕРШЕНИИ стройки — всегда
/// (`building.inc/ontagstates.inc:129-132`); а вызов при создании объекта
/// (`building.inc/initial.inc:130-135`) лежит ВНУТРИ ветки
/// `GetPlayerRaceTagByHandle(...) = gc_racetag_misc` (`initial.inc:98`), то
/// есть только у зданий расы `misc` (нейтральные постройки карты). Здание
/// ИГРОКА получает `anim`-детей только по достройке — так и делает наш
/// `detail_state` клиента. `None` — такого `.prop` в игре нет (у большинства
/// зданий второй детали, а часто и первой, не существует).
pub fn building_anim_sid(game_dir: &Path, sid: &str, index: u8) -> Option<String> {
    let prop_path = find_prop(game_dir, RACE_BUILDINGS, sid)?;
    let prop = actor::flatten_prop_with_refurl(game_dir, &prop_path);
    let actor_base = actor::get(&prop, "LODActorName").unwrap_or(sid);
    let child = format!("{actor_base}anim{}", if index == 0 { "" } else { "2" });
    find_prop(game_dir, RACE_BUILDINGS, &child).map(|_| child)
}

/// Анимированная деталь здания: подъёмник золотой шахты, колесо копра
/// угольной, лопасти мельницы. Скелетная `.oss` с единственным циклом `idle`
/// в режиме `aamLoop`.
///
/// **Дубль вместо ссылки** (решение владельца §18.4). В оригинале
/// `euriroanim.prop:9-10,17` и `eurcoaanim2.prop` ссылаются на меш и материал
/// ЗОЛОТОЙ шахты — то есть железная и вторая угольная детали физически те же
/// байты. У нас разбор идёт по `.prop` ребёнка, и результат кэшируется под
/// ЕГО именем (`buildings-euriroanim.model.bin`): картинка та же, но ассет
/// независим и заменяем, а исходный `eurgolanim` при подмене не пострадает.
///
/// Масштаб — РОДИТЕЛЬСКИЙ (`docs/spec/model-scale.md` §3.5): ребёнок берёт
/// трансформ родителя целиком, а его собственный `.prop` наследует 0.5 от
/// `refbuildingattach.prop`, тогда как у шахты 0.51.
pub fn load_building_anim(game_dir: &Path, sid: &str, index: u8) -> Result<UnitModel> {
    let child = building_anim_sid(game_dir, sid, index)
        .with_context(|| format!("у здания {sid} нет анимированной детали #{index}"))?;
    let mut model = load_model(game_dir, RACE_BUILDINGS, &child)?;
    model.scale = default_scale(game_dir, RACE_BUILDINGS, sid);
    Ok(model)
}

/// Общий разбор варианта здания: корпус (`attach = false`) или ребёнок-довесок
/// (`attach = true`, актёр `<actor>a`). Имя меша в `ActorList` —
/// `<actor><suffix>[a].mesh`, выбирается [`actor::select_named_mesh`].
fn variant_model(game_dir: &Path, sid: &str, stage: BuildStage, attach: bool) -> Result<UnitModel> {
    let prop_path = find_prop(game_dir, RACE_BUILDINGS, sid)
        .with_context(|| format!("нет buildings/{sid}.prop — здание {sid} не найдено"))?;
    let prop = actor::flatten_prop_with_refurl(game_dir, &prop_path);
    let actor_base = actor::get(&prop, "LODActorName").unwrap_or(sid).to_string();
    // Корпус носит материал здания из `.prop`, довесок — материал стадии
    // (`ontagstates.inc:119-125,257,286`), у рынков с пасхальным исключением.
    let material_name = if attach {
        stage.child_material_for_actor(&actor_base).to_string()
    } else {
        actor::get(&prop, "DefaultMaterialName")
            .map(str::to_string)
            .unwrap_or_else(|| sid.to_string())
    };
    let suffix = stage.suffix();
    // ПРОТОКОЛ НАХОДКИ 8 (кирпич N-K61, п. 3). Скрипт оригинала имя меша
    // довеска СКЛЕИВАЕТ: `SetGameObjectActorNameByHandle(child,
    // actor+'a.mesh')` при `actor = '<actor>.mesh'`
    // (`building.inc/ontagstates.inc:118`, то же `miscext.script:1587`) — то
    // есть физически просит `<actor>.mesha.mesh`, которого нет ни в одном
    // `.actor`. Совпадение с нашим `<actor>a.mesh` держится ТОЛЬКО на откате
    // движка к `ActorIndex = 0` (первый меш `<actor>a.actor`). Отсюда прямой
    // запрет «чинить» достроенное здание выбором варианта из `Mesh[k]` по
    // имени: любой выбор, кроме первого меша, разошёлся бы с оригиналом.
    let (actor_name, variant_mesh) = if attach {
        (
            format!("{actor_base}a"),
            format!("{actor_base}{suffix}a.mesh"),
        )
    } else {
        (actor_base.clone(), format!("{actor_base}{suffix}.mesh"))
    };

    let actors_root = game_dir.join("data").join("actors");
    let actor_path = text::find_file(&actors_root, &actor_name, "actor")
        .with_context(|| format!("{actor_name}.actor не найден под {}", actors_root.display()))?;
    let actor_flat = actor::flatten(&fs::read_to_string(&actor_path)?);
    let mesh_path = actor::select_named_mesh(game_dir, &actor_flat, &variant_mesh)
        .with_context(|| format!("в {} нет варианта {variant_mesh}", actor_path.display()))?;
    let (frames, uvs, indices, fps, colors) = load_mesh_geometry(&mesh_path)?;
    // Фолбэк текстуры довеска (кирпич N-I2, решение владельца 21.08 по замеру
    // `world-effects.md` §3.1): материала `eurmara` в поставке нет, а на кадре
    // оригинала деталь готового рынка ТЕКСТУРИРОВАНА — движок закрывает
    // несуществующий материал диффузкой базового здания. Имя базы — без
    // хвостовой `a` (`eurmara` → `eurmar`), и берётся оно только когда
    // материал стадии в `.mat` не найден.
    let material = text::find_material(game_dir, &material_name).or_else(|| {
        if !attach {
            return None;
        }
        let base = material_name.strip_suffix('a')?;
        text::find_material(game_dir, base)
    });
    let (texture_path, team_mask, material) = split_material(material);
    Ok(UnitModel {
        sid: format!("{sid}{suffix}{}", if attach { "a" } else { "" }),
        mesh_path,
        // Стадии стройки, руины и леса — тот же объект: масштаб берётся из
        // `.prop` здания (§3.5, дети печутся масштабом родителя).
        scale: scale_from_flat(&prop),
        texture_path,
        team_mask,
        material,
        fps,
        cycles: Vec::new(),
        frames,
        uvs,
        indices,
        colors,
    })
}

/// Загрузка модели любой расы с кэшем. Ключ кэша включает расу: sid'ы
/// юнитов и зданий пересекаются (напр. `misblg`), а кэш юнитов уже
/// разложен по `<sid>.model.bin` — его имя сохранено.
pub fn load_model(game_dir: &Path, race: &str, sid: &str) -> Result<UnitModel> {
    let cache_file = cache_dir().join(if race == RACE_UNITS {
        format!("{sid}.model.bin")
    } else {
        format!("{race}-{sid}.model.bin")
    });
    cached_model(&cache_file, sid, None, || {
        load_model_uncached(game_dir, race, sid)
    })
}

/// Родитель может назначить тому же ребёнку другую секцию .mat.
/// Сверяем её имя и версию до декодирования кадров, в том числе при
/// чередовании загрузок ребёнка и самостоятельного объекта с тем же sid.
fn decode_model(bytes: &[u8], sid: &str, material: Option<&str>) -> Option<UnitModel> {
    let config = bincode::config::standard();
    let ((ver, key), offset) =
        bincode::serde::borrow_decode_from_slice::<(u32, Option<&str>), _>(bytes, config).ok()?;
    if ver != CACHE_VERSION || key != material {
        return None;
    }
    let (model, _) =
        bincode::serde::decode_from_slice::<UnitModel, _>(&bytes[offset..], config).ok()?;
    (model.sid == sid).then_some(model)
}

fn cached_model(
    path: &Path,
    sid: &str,
    material: Option<&str>,
    load: impl FnOnce() -> Result<UnitModel>,
) -> Result<UnitModel> {
    if let Some(model) = fs::read(path)
        .ok()
        .and_then(|bytes| decode_model(&bytes, sid, material))
    {
        return Ok(model);
    }
    let model = load()?;
    if path
        .parent()
        .is_some_and(|dir| fs::create_dir_all(dir).is_ok())
    {
        if let Ok(bytes) = bincode::serde::encode_to_vec(
            (CACHE_VERSION, material, &model),
            bincode::config::standard(),
        ) {
            let _ = fs::write(path, bytes);
        }
    }
    Ok(model)
}

/// Полный путь импорта без кэша: `.prop` → `.actor` → `.oss`/`.osm` + `.aaf` + `.mat`.
pub fn load_unit_uncached(game_dir: &Path, sid: &str) -> Result<UnitModel> {
    load_model_uncached(game_dir, RACE_UNITS, sid)
}

/// Полный путь импорта без кэша для произвольной расы. У зданий актёр
/// перечисляет несколько мешей (стадии стройки `<sid>1..4`, руины
/// `<sid>_death*`) — берём достроенный (`DefaultMeshName`), а внутри варианта
/// — лучший LOD (не заглушку `*b.osm`; спека `docs/spec/acl-lod.md` §4).
pub fn load_model_uncached(game_dir: &Path, race: &str, sid: &str) -> Result<UnitModel> {
    load_model_uncached_with(game_dir, race, sid, None)
}

/// Найти `.prop` объекта. Дети композитов лежат в подпапке `attach/`
/// (кони, паруса), либо рядом (колёса артиллерии) — пробуем оба места.
fn find_prop(game_dir: &Path, race: &str, sid: &str) -> Option<PathBuf> {
    let base = game_dir.join("data").join("objects").join(race);
    let direct = base.join(format!("{sid}.prop"));
    if direct.is_file() {
        return Some(direct);
    }
    let attach = base.join("attach").join(format!("{sid}.prop"));
    attach.is_file().then_some(attach)
}

/// Ссылки объекта, разложенные ОДИН раз: `.prop` (с развёрнутым `refurl`
/// первой строки — алжирские здания и колёса артиллерии берут `LODActorName`
/// у родителя), актёр и имя библиотеки циклов.
///
/// Живёт отдельно затем, что путь «объект → его `.aaf`» нужен не только
/// загрузчику модели: реестр библиотек анимаций (`coverage/anim.ron`)
/// проверяется тем же кодом, которым клиент читает кадры, а не его копией.
pub struct ObjectRefs {
    pub prop_path: PathBuf,
    pub prop: Vec<(String, String)>,
    pub actor_name: String,
    pub actor_path: PathBuf,
    pub actor_flat: Vec<(String, String)>,
    /// `FrameAnimationCyclesLibName`, иначе имя актёра.
    pub anim_lib: String,
}

impl ObjectRefs {
    /// Файл циклов объекта: путь из актёра (`Animations.LoadFromFile`), иначе
    /// `data/animations/aaf/<anim_lib>.aaf`. `None` — циклов у объекта нет.
    pub fn aaf_path(&self, game_dir: &Path) -> Option<PathBuf> {
        actor::get(&self.actor_flat, "Animations.LoadFromFile")
            .map(|rel| text::resolve_game_path(game_dir, rel))
            .filter(|p| p.is_file())
            .or_else(|| {
                let p = game_dir
                    .join("data")
                    .join("animations")
                    .join("aaf")
                    .join(format!("{}.aaf", self.anim_lib));
                p.is_file().then_some(p)
            })
    }
}

/// Разложить ссылки объекта: `data/objects/<race>/<sid>.prop` → `.actor`.
pub fn object_refs(game_dir: &Path, race: &str, sid: &str) -> Result<ObjectRefs> {
    let prop_path = find_prop(game_dir, race, sid)
        .with_context(|| format!("нет {race}/{sid}.prop — объект {sid} не найден"))?;
    let prop = actor::flatten_prop_with_refurl(game_dir, &prop_path);
    let actor_name = actor::get(&prop, "LODActorName").unwrap_or(sid).to_string();
    let anim_lib = actor::get(&prop, "FrameAnimationCyclesLibName")
        .unwrap_or(&actor_name)
        .to_string();
    let actors_root = game_dir.join("data").join("actors");
    let actor_path = text::find_file(&actors_root, &actor_name, "actor")
        .with_context(|| format!("{actor_name}.actor не найден под {}", actors_root.display()))?;
    let actor_flat = actor::flatten(&fs::read_to_string(&actor_path)?);
    Ok(ObjectRefs {
        prop_path,
        prop,
        actor_name,
        actor_path,
        actor_flat,
        anim_lib,
    })
}

/// Имя библиотеки циклов объекта (`.aaf` без расширения, в нижнем регистре) —
/// ровно то, что прочитает загрузчик модели. `None` — объекта нет или циклов
/// у него нет.
pub fn anim_lib_of(game_dir: &Path, race: &str, sid: &str) -> Option<String> {
    let refs = object_refs(game_dir, race, sid).ok()?;
    refs.aaf_path(game_dir)?
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
}

/// Как [`load_model_uncached`], но с материалом, назначенным родителем
/// (`autochildrenproperty.DefaultMaterialName` у коня — `horseblack`, а не
/// материал из собственного `.prop` ребёнка).
pub fn load_model_uncached_with(
    game_dir: &Path,
    race: &str,
    sid: &str,
    material_override: Option<&str>,
) -> Result<UnitModel> {
    load_model_uncached_full(game_dir, race, sid, material_override, None)
}

/// Полный вход: сверх материала можно задать и ВАРИАНТ меша объекта
/// (`ActorList.Items[i].Name`) — так берутся отдельные инструменты из
/// набора крестьянина (`peaaus_hammer.mesh` вместо `DefaultMeshName`).
pub fn load_model_uncached_full(
    game_dir: &Path,
    race: &str,
    sid: &str,
    material_override: Option<&str>,
    mesh_override: Option<&str>,
) -> Result<UnitModel> {
    let refs = object_refs(game_dir, race, sid)?;
    let ObjectRefs {
        prop,
        actor_path,
        actor_flat,
        ..
    } = &refs;
    let default_mesh = mesh_override
        .map(str::to_string)
        .or_else(|| actor::get(prop, "DefaultMeshName").map(str::to_string));
    let material_name = material_override
        .map(str::to_string)
        .or_else(|| actor::get(prop, "DefaultMaterialName").map(str::to_string))
        .unwrap_or_else(|| sid.to_string());
    let mesh_path = actor::select_mesh(game_dir, actor_flat, default_mesh.as_deref())
        .with_context(|| format!("в {} не выбран меш для {sid}", actor_path.display()))?;

    // Циклы: путь из актёра, иначе по имени библиотеки; их отсутствие не фатально.
    let aaf_path = refs.aaf_path(game_dir);
    let cycles = match &aaf_path {
        Some(p) => text::parse_aaf(&fs::read_to_string(p)?)
            .with_context(|| format!("разбор {}", p.display()))?,
        None => Vec::new(),
    };

    let (frames, uvs, indices, fps, colors) = load_mesh_geometry(&mesh_path)?;
    let (texture_path, team_mask, material) =
        split_material(text::find_material(game_dir, &material_name));

    Ok(UnitModel {
        sid: sid.to_string(),
        mesh_path,
        scale: scale_from_flat(prop),
        texture_path,
        team_mask,
        material,
        fps,
        cycles,
        frames,
        uvs,
        indices,
        colors,
    })
}

/// Материал → (путь диффузки, маска масти, свойства). Материала нет — текстуры нет и
/// красить нечего (`a = 0` у оригинала, `player-color.md` §9 п. 2).
fn split_material(
    info: Option<text::MaterialInfo>,
) -> (Option<PathBuf>, bool, Option<MaterialProperties>) {
    match info {
        Some(m) => {
            let properties = MaterialProperties::from(&m);
            (m.texture, m.team_mask, Some(properties))
        }
        None => (None, false, None),
    }
}

/// Рендер-геометрия меша: кадры позиций, uv, индексы, fps, вершинные цвета.
pub type MeshGeometry = (
    VertexFrames,
    Vec<[f32; 2]>,
    Vec<u32>,
    u32,
    Option<Vec<[f32; 4]>>,
);

/// Геометрия одного меша `.oss`/`.osm` → рендер-кадры, uv, индексы, fps и
/// (только у `.osm` окружения) запечённые вершинные цвета.
fn load_mesh_geometry(mesh_path: &Path) -> Result<MeshGeometry> {
    let bytes = fs::read(mesh_path)
        .with_context(|| format!("не читается модель {}", mesh_path.display()))?;
    let ext = mesh_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let (vertex_frames, uv, tris, fps, mesh_colors) = match ext.as_str() {
        // `.oss` вершинных цветов не несёт: формат их не предусматривает.
        "oss" => {
            let m = oss::parse(&bytes).with_context(|| format!("{}", mesh_path.display()))?;
            (m.bake_all(), m.uv, m.tris, m.fps, None)
        }
        "osm" => {
            let m = osm::parse(&bytes).with_context(|| format!("{}", mesh_path.display()))?;
            let colors = m.colors;
            let frames = m.frames.into_iter().map(|f| f.positions).collect();
            (frames, m.uv, m.tris, 30, colors)
        }
        other => bail!("неизвестное расширение модели: {other:?}"),
    };
    let (frames, uvs, indices, source) = build_render_mesh_indexed(&vertex_frames, &uv, &tris);
    // Дубли пары (позиция, uv) берут цвет своей ИСХОДНОЙ вершины: цвет в файле
    // задан на вершину меша, а не на угол треугольника.
    let colors = mesh_colors.map(|src| source.iter().map(|&i| src[i as usize]).collect());
    Ok((frames, uvs, indices, fps, colors))
}

/// Часть составного юнита: модель + номер ВАРИАНТА меша внутри дочернего
/// объекта.
#[derive(Debug, Clone)]
pub struct UnitPart {
    pub model: UnitModel,
    /// `SetGameObjectActorIndex` оригинала: у ребёнка со списком мешей часть
    /// показывается, только когда движок выбрал этот номер. Единственный такой
    /// ребёнок в игре — инструмент крестьянина (`gc_actor_peasant_*`,
    /// dmscript.global:928-934, выбор — `_unit_ManagePeasantAttach`,
    /// unit.script:6981-7019). `None` — часть видна всегда (конь, колесо,
    /// парус, сам корпус).
    pub variant: Option<u32>,
}

/// Части составного юнита: `[0]` — родитель (всадник/лафет/корпус), далее дети
/// из `autochildrenproperty` в порядке `.prop` (кони, колёса, паруса,
/// инструмент). У некомпозитных классов — один элемент. Материал ребёнка берём
/// из объявления родителя. Ребёнок со списком мешей (инструмент крестьянина)
/// разворачивается в НЕСКОЛЬКО частей — по одной на вариант, с номером в
/// [`UnitPart::variant`]. Не загрузившийся ребёнок пропускается с `warn`
/// (спека `docs/spec/cavalry-actor.md` §6, §7.1).
pub fn load_unit_parts(game_dir: &Path, sid: &str) -> Result<Vec<UnitPart>> {
    let mut parts = vec![UnitPart {
        model: load_unit(game_dir, sid)?,
        variant: None,
    }];
    let prop_path = match find_prop(game_dir, RACE_UNITS, sid) {
        Some(p) => p,
        None => return Ok(parts),
    };
    // Ребёнок берёт трансформ родителя целиком (`docs/spec/model-scale.md`
    // §3.5, §6.2 п.1): конь кирасира по своему `.prop` живёт на 0.5
    // (`refunitattach.prop`), а всадник — на 0.5375 (`refunithorse.prop`), и
    // при «своём» масштабе конь оказался бы на 7 % мельче седока.
    let parent_scale = parts[0].model.scale;
    let prop = actor::flatten_prop_with_refurl(game_dir, &prop_path);
    for child in actor::child_decls(&prop) {
        if child.meshes.len() > 1 {
            for (k, mesh) in child.meshes.iter().enumerate() {
                match load_model_child_variant(game_dir, &child.base_name, &child.material, mesh) {
                    Ok(mut m) => {
                        m.scale = parent_scale;
                        parts.push(UnitPart {
                            model: m,
                            variant: Some(k as u32),
                        });
                    }
                    Err(e) => log_child_miss(mesh, &e),
                }
            }
            continue;
        }
        match load_model_child(game_dir, &child.base_name, &child.material) {
            Ok(mut m) => {
                m.scale = parent_scale;
                parts.push(UnitPart {
                    model: m,
                    variant: None,
                });
            }
            Err(e) => {
                // Ребёнок обязателен в оригинале, но у нас класс деградирует
                // до «только родитель», а не падает.
                log_child_miss(&child.base_name, &e);
            }
        }
    }
    Ok(parts)
}

/// Один ВАРИАНТ меша дочернего объекта (`peaaus_hammer.mesh` у набора
/// `peaaus_tools`). `sid` модели — имя меша без расширения: под ним она и
/// кэшируется, и печётся в VAT, поэтому варианты не затирают друг друга.
fn load_model_child_variant(
    game_dir: &Path,
    child_sid: &str,
    material: &str,
    mesh_name: &str,
) -> Result<UnitModel> {
    let stem = mesh_name
        .rsplit_once('.')
        .map(|(head, _)| head)
        .unwrap_or(mesh_name)
        .to_string();
    let cache_file = cache_dir().join(format!("{stem}.model.bin"));
    let mat = (!material.is_empty()).then_some(material);
    cached_model(&cache_file, &stem, mat, || {
        let mut model =
            load_model_uncached_full(game_dir, RACE_UNITS, child_sid, mat, Some(mesh_name))?;
        model.sid.clone_from(&stem);
        Ok(model)
    })
}

/// Файл ребёнка ключуется его собственным sid (`reiter_horse.model.bin`),
/// назначенный родителем материал проверяется в заголовке.
fn load_model_child(game_dir: &Path, child_sid: &str, material: &str) -> Result<UnitModel> {
    let cache_file = cache_dir().join(format!("{child_sid}.model.bin"));
    let mat = (!material.is_empty()).then_some(material);
    cached_model(&cache_file, child_sid, mat, || {
        load_model_uncached_with(game_dir, RACE_UNITS, child_sid, mat)
    })
}

fn log_child_miss(sid: &str, e: &anyhow::Error) {
    eprintln!("importer: часть {sid} не загрузилась ({e:#}) — класс без неё");
}

/// Кадры позиций: `frames[кадр][вершина]`.
pub type VertexFrames = Vec<Vec<[f32; 3]>>;

/// Дублирование вершин по уникальным парам (позиция, uv) + отражение v.
/// Порядок рендер-вершин детерминирован (по первому появлению в индексах).
pub fn build_render_mesh(
    vertex_frames: &[Vec<[f32; 3]>],
    uv: &[[f32; 2]],
    tris: &[Tri],
) -> (VertexFrames, Vec<[f32; 2]>, Vec<u32>) {
    let (frames, uvs, indices, _) = build_render_mesh_indexed(vertex_frames, uv, tris);
    (frames, uvs, indices)
}

/// То же, что [`build_render_mesh`], плюс карта «рендер-вершина → исходная
/// вершина меша». По ней переносятся пер-вершинные атрибуты файла (вершинные
/// цвета `.osm`): дублирование по парам (позиция, uv) множит вершины, а цвет
/// в файле задан на исходную.
pub fn build_render_mesh_indexed(
    vertex_frames: &[Vec<[f32; 3]>],
    uv: &[[f32; 2]],
    tris: &[Tri],
) -> (VertexFrames, Vec<[f32; 2]>, Vec<u32>, Vec<u32>) {
    let mut map: HashMap<(u32, u32), u32> = HashMap::new();
    let mut pairs: Vec<(u32, u32)> = Vec::new();
    let mut indices = Vec::with_capacity(tris.len() * 3);
    for t in tris {
        for corner in 0..3 {
            let key = (t.v[corner], t.st[corner]);
            let idx = *map.entry(key).or_insert_with(|| {
                pairs.push(key);
                (pairs.len() - 1) as u32
            });
            indices.push(idx);
        }
    }
    let uvs = pairs
        .iter()
        .map(|&(_, sti)| {
            let [u, v] = uv[sti as usize];
            [u, 1.0 - v]
        })
        .collect();
    let frames = vertex_frames
        .iter()
        .map(|frame| {
            pairs
                .iter()
                .map(|&(vi, _)| frame[vi as usize])
                .collect::<Vec<_>>()
        })
        .collect();
    let source = pairs.iter().map(|&(vi, _)| vi).collect();
    (frames, uvs, indices, source)
}

/// Сглаженные нормали по усреднению нормалей граней (для CPU-морфа в viewer).
pub fn smooth_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut acc = vec![[0.0f32; 3]; positions.len()];
    for tri in indices.chunks_exact(3) {
        let [a, b, c] = [
            positions[tri[0] as usize],
            positions[tri[1] as usize],
            positions[tri[2] as usize],
        ];
        let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let n = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        for &i in tri {
            let v = &mut acc[i as usize];
            v[0] += n[0];
            v[1] += n[1];
            v[2] += n[2];
        }
    }
    for v in &mut acc {
        let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if len > 1e-12 {
            v[0] /= len;
            v[1] /= len;
            v[2] /= len;
        } else {
            *v = [0.0, 0.0, 1.0];
        }
    }
    acc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_material_cache_checks_parent_override_before_reuse() {
        assert_eq!(split_material(None), (None, false, None));
        let info = text::MaterialInfo {
            texture: Some("same.dds".into()),
            team_mask: true,
            face_culling: text::FaceCulling::NoCull,
            blending: text::BlendingMode::Transparency,
            back: text::FaceProperties {
                shininess: 7,
                ..Default::default()
            },
            no_lighting: true,
            ignore_fog: true,
            ..Default::default()
        };
        let (texture_path, team_mask, material) = split_material(Some(info.clone()));
        let model = UnitModel {
            sid: "part".into(),
            mesh_path: "part.osm".into(),
            scale: ObjectScale::default(),
            texture_path,
            team_mask,
            material,
            fps: 30,
            cycles: vec![],
            frames: vec![],
            uvs: vec![],
            indices: vec![],
            colors: None,
        };
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("part-{}-{nonce}.model.bin", std::process::id()));
        fs::File::create_new(&path).unwrap();
        // Старый заголовок без переопределения. Должен вызвать импорт.
        let stale =
            bincode::serde::encode_to_vec((CACHE_VERSION - 1, &model), bincode::config::standard())
                .unwrap();
        fs::write(&path, stale).unwrap();
        cached_model(&path, "part", Some("a"), || Ok(model)).unwrap();
        let hit = cached_model(&path, "part", Some("a"), || panic!("промах кэша")).unwrap();
        let bytes = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert!(decode_model(&bytes, "part", Some("b")).is_none());
        assert!(decode_model(&bytes, "part", None).is_none());
        assert!(decode_model(&bytes, "other", Some("a")).is_none());
        assert_eq!(hit.texture_path, info.texture);
        assert!(hit.team_mask);
        let props = hit.material.unwrap();
        assert_eq!(props.front, info.front);
        assert_eq!(props.back, info.back);
        assert_eq!(props.face_culling, info.face_culling);
        assert_eq!(props.blending, info.blending);
        assert!(props.no_lighting && props.ignore_fog);
    }

    #[test]
    fn model_material_cache_round_trip_from_game() {
        let Ok(game) = find_game_dir(None) else {
            eprintln!("SKIP: Steam-копия Cossacks 3 не найдена");
            return;
        };
        for sid in ["pikeman", "battleship"] {
            let model = load_unit_uncached(&game, sid).unwrap();
            let bytes = bincode::serde::encode_to_vec(
                (CACHE_VERSION, None::<&str>, &model),
                bincode::config::standard(),
            )
            .unwrap();
            let cached = decode_model(&bytes, sid, None).expect("декодирование кэша модели");
            assert!(model.material.is_some());
            assert_eq!(model.material, cached.material);
            assert_eq!(model.team_mask, cached.team_mask);
            assert_eq!(model.texture_path, cached.texture_path);
        }
    }

    #[test]
    fn render_mesh_dedup_and_vflip() {
        // два треугольника делят вершины, но у второго угол 2 имеет другой st
        // → появляется ровно одна дополнительная рендер-вершина
        let frames = vec![vec![[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]];
        let uv = vec![[0.0f32, 0.0], [1.0, 0.25], [0.0, 1.0]];
        let tris = vec![
            Tri {
                v: [0, 1, 2],
                st: [0, 1, 2],
            },
            Tri {
                v: [0, 1, 2],
                st: [0, 1, 1],
            },
        ];
        let (f, uvs, idx) = build_render_mesh(&frames, &uv, &tris);
        assert_eq!(idx, vec![0, 1, 2, 0, 1, 3]);
        assert_eq!(uvs.len(), 4);
        assert_eq!(f[0].len(), 4);
        // v отражается: (1.0, 0.25) → (1.0, 0.75)
        assert_eq!(uvs[1], [1.0, 0.75]);
        // дубль вершины 2 с uv №1 берёт её позицию
        assert_eq!(f[0][3], [0.0, 1.0, 0.0]);
    }

    /// Список материалов слота: сосна — три имени на любом из четырёх слотов
    /// (`env/pine.prop:20-50`). Сохранена форма ЗАПИСИ, не файл целиком:
    /// `Static`, `ClassName` и летний список выброшены как лишние здесь, а
    /// зимний оставлен нарочно — разбор обязан пройти мимо него.
    #[test]
    fn env_slot_materials_of_pine() {
        let text = "\
materialproperty : section.begin
   Mesh : struct.begin
      [0] : struct.begin
         Enabled = False
         DefaultMaterialName = pine1
         RandomMaterialName = True
         UseableMaterials : struct.begin
            [0] = pine1
            [1] = pine2
            [2] = pine3
         struct.end
         UseableWinterMaterials : struct.begin
            [0] = pine1w
         struct.end
      struct.end
      [1] : struct.begin {refkey=materialproperty.Mesh[0]}
         DefaultMaterialName = pine1
         RandomMaterialName = True
         UseableMaterials[0] = pine1
         UseableMaterials[1] = pine2
         UseableMaterials[2] = pine3
      struct.end
   struct.end
section.end
";
        let flat = actor::flatten(text);
        let want = ["pine1", "pine2", "pine3"];
        // Обе формы записи списка (struct.begin и плоская) дают один список.
        assert_eq!(env_slot_materials(&flat, 0), want);
        assert_eq!(env_slot_materials(&flat, 1), want);
        // Слота №2 в файле нет — откат к нулевому, как делает refkey.
        assert_eq!(env_slot_materials(&flat, 2), want);
        // Зимний список — не наш: сезон ещё не перенесён (находка 2 ревизии).
        assert!(!env_slot_materials(&flat, 0).iter().any(|m| m == "pine1w"));
    }

    /// `RandomMaterialName = False` — розыгрыша нет, материал один, сколько бы
    /// имён ни лежало в списке (`env/field.prop:41-86`: семь имён, флаг снят).
    #[test]
    fn env_slot_materials_without_random_take_default() {
        let text = "\
materialproperty : section.begin
   Mesh : struct.begin
      [0] : struct.begin
         DefaultMaterialName = field
         RandomMaterialName = False
         UseableMaterials : struct.begin
            [0] = field1
            [1] = field2
         struct.end
      struct.end
      [1] : struct.begin {refkey=materialproperty.Mesh[0]}
         DefaultMaterialName = field
         UseableMaterials[0] = field1
      struct.end
   struct.end
section.end
";
        let flat = actor::flatten(text);
        assert_eq!(env_slot_materials(&flat, 0), ["field"]);
        // Слот без своего флага наследует нулевой — тоже без розыгрыша.
        assert_eq!(env_slot_materials(&flat, 1), ["field"]);
    }

    /// Повторы в списке — не варианты: у пня три записи `pinestump`
    /// (`env/pinestump.prop:27-31`), а материал один. Запись здесь взята
    /// ПЛОСКОЙ формой (`env/minegold.prop:24-25`) — разбор обязан читать обе.
    /// У морского камня слоты РАЗНЫЕ (`env/rocksea1.prop:35, 60`) — берётся
    /// слот своего меша.
    #[test]
    fn env_slot_materials_dedup_and_per_slot() {
        let stump = actor::flatten(
            "\
materialproperty : section.begin
   Mesh[0].DefaultMaterialName = pinestump
   Mesh[0].RandomMaterialName = True
   Mesh[0].UseableMaterials[0] = pinestump
   Mesh[0].UseableMaterials[1] = pinestump
   Mesh[0].UseableMaterials[2] = pinestump
section.end
",
        );
        assert_eq!(env_slot_materials(&stump, 0), ["pinestump"]);

        let sea = actor::flatten(
            "\
materialproperty : section.begin
   Mesh : struct.begin
      [0] : struct.begin
         DefaultMaterialName = rocksea1
         RandomMaterialName = True
         UseableMaterials : struct.begin
            [0] = rocksea1
         struct.end
      struct.end
      [1] : struct.begin {refkey=materialproperty.Mesh[0]}
         DefaultMaterialName = rocksea2
         RandomMaterialName = True
         UseableMaterials[0] = rocksea2
      struct.end
   struct.end
section.end
",
        );
        assert_eq!(env_slot_materials(&sea, 0), ["rocksea1"]);
        assert_eq!(env_slot_materials(&sea, 1), ["rocksea2"]);
    }

    /// Разбор сквозного номера сочетания: младший разряд — меш, старший —
    /// материал. Клиент даёт `variant = хэш % env_variants`, и оба разряда
    /// обязаны пробежать все значения, не съезжая синхронно.
    #[test]
    fn env_combination_index_splits_into_two_draws() {
        let (meshes, materials) = (4usize, 3usize);
        let mut seen = std::collections::BTreeSet::new();
        for variant in 0..meshes * materials {
            seen.insert((variant % meshes, (variant / meshes) % materials));
        }
        assert_eq!(seen.len(), 12, "все 12 сочетаний сосны различны");
        // Хэш крупнее числа сочетаний ложится по модулю без выхода за край.
        for h in [0usize, 5, 11, 12, 4097] {
            let v = h % (meshes * materials);
            assert!(v % meshes < meshes && (v / meshes) % materials < materials);
        }
    }

    /// Выбор варианта меша объекта окружения (`RandomMeshName`): `actor_items`
    /// возвращает все `<sid>N.mesh`, а индекс варианта берётся по модулю — так
    /// хэш координат всегда попадает в существующий вариант. Текст — точная
    /// форма `pine.actor` игры.
    #[test]
    fn env_variant_wraps_by_modulo() {
        let text = "\
section.begin
   ActorList.Items[0].Name = pine1.mesh
   ActorList.Items[0].LODList.Items[0].MeshObjects.LoadFromFile = .\\a\\pine1.osm
   ActorList.Items[1].Name = pine2.mesh
   ActorList.Items[1].LODList.Items[0].MeshObjects.LoadFromFile = .\\a\\pine2.osm
   ActorList.Items[2].Name = pine3.mesh
   ActorList.Items[2].LODList.Items[0].MeshObjects.LoadFromFile = .\\a\\pine3.osm
   ActorList.Items[3].Name = pine4.mesh
   ActorList.Items[3].LODList.Items[0].MeshObjects.LoadFromFile = .\\a\\pine4.osm
section.end
";
        let items = actor::actor_items(&actor::flatten(text));
        assert_eq!(items.len(), 4);
        // Хэш любой величины ложится в вариант по модулю — без выхода за край.
        for h in [0usize, 1, 2, 3, 4, 5, 7, 100, 4097] {
            let it = &items[h % items.len()];
            assert_eq!(it.name, format!("pine{}.mesh", h % 4 + 1));
        }
    }

    /// Габарит и разворот читаются из плоских ключей объекта, а отсутствие
    /// ключей даёт куб шаблона (`refbuilding.prop:85-94`).
    #[test]
    fn prop_shape_reads_aabb_and_roll() {
        // Ключи и значения — `data/objects/buildings/denhou.prop:59-64,116`.
        let text = "\
collisionmeshproperty : section.begin
   CustomBoundingAABBMin.X = -0.90
   CustomBoundingAABBMin.Y = -0.15
   CustomBoundingAABBMin.Z = -0.55
   CustomBoundingAABBMax.X = 1.35
   CustomBoundingAABBMax.Y = 1.00
   CustomBoundingAABBMax.Z = 0.95
section.end
directionupproperty : section.begin
   DefaultRollAngle = 135
section.end
";
        let s = shape_from_prop(text);
        assert_eq!(s.aabb_min, [-0.90, -0.15, -0.55]);
        assert_eq!(s.aabb_max, [1.35, 1.00, 0.95]);
        assert_eq!(s.roll_deg, 135.0);
        assert!(s.aabb_custom);

        // Нет ключей — куб ±0.5 и нулевой разворот.
        let d = shape_from_prop("mainproperty : section.begin\n   BaseName = x\nsection.end\n");
        assert_eq!(d.aabb_min, [-0.5; 3]);
        assert_eq!(d.aabb_max, [0.5; 3]);
        assert_eq!(d.roll_deg, 0.0);
        assert!(!d.aabb_custom);
    }

    /// Обе формы записи `DefaultScale` дают одно и то же число
    /// (`docs/spec/model-scale.md` §3.2, §7 п.6). Тексты — точные формы
    /// `aushou.prop:108-112` и `pine1.prop:106-115`.
    #[test]
    fn scale_reads_both_prop_forms() {
        let delta = "\
scaleproperty : section.begin {refurl=.\\data\\objects\\ref\\refbuilding.prop; refkey=scaleproperty}
   DefaultScale.X = 0.5044
   DefaultScale.Y = 0.5044
   DefaultScale.Z = 0.5044
section.end
";
        let s = scale_from_flat(&actor::flatten(delta));
        assert_eq!(s.xyz, [0.5044_f32; 3]);
        assert!(!s.random);
        assert_eq!((s.min_factor, s.max_factor), (1.0, 1.0));

        let structural = "\
scaleproperty : section.begin {refurl=.\\data\\objects\\ref\\refenv.prop; refkey=scaleproperty}
   DefaultScale : struct.begin
      X = 0.475
      Y = 0.475
      Z = 0.475
   struct.end
   RandomScale = True
   MinScaleFactor = 0.95
   MaxScaleFactor = 1.15
section.end
";
        let s = scale_from_flat(&actor::flatten(structural));
        assert_eq!(s.xyz, [0.475_f32; 3]);
        assert!(s.random);
        assert_eq!((s.min_factor, s.max_factor), (0.95_f32, 1.15_f32));
        assert_eq!(s.uniform(), 0.475_f32);
    }

    /// Анизотропия (`ferry.prop:112-116`) читается покомпонентно, а полное
    /// отсутствие секции — единица, а не «0.5 наугад» (§5.1: подставлять 1
    /// нельзя ТОЛЬКО пока не развёрнута цепочка refurl, а её разворачивает
    /// [`default_scale`]).
    #[test]
    fn scale_anisotropic_and_absent() {
        let ferry = "\
scaleproperty : section.begin {refurl=.\\data\\objects\\ref\\refbuilding.prop; refkey=scaleproperty}
   DefaultScale.X = 0.63
   DefaultScale.Y = 0.575
   DefaultScale.Z = 0.69
section.end
";
        assert_eq!(
            scale_from_flat(&actor::flatten(ferry)).xyz,
            [0.63_f32, 0.575, 0.69]
        );
        let none = scale_from_flat(&actor::flatten(
            "mainproperty : section.begin\n   BaseName = x\nsection.end\n",
        ));
        assert_eq!(none, ObjectScale::default());
        assert_eq!(none.xyz, [1.0_f32; 3]);
    }

    #[test]
    fn normals_of_flat_triangle() {
        let pos = [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let n = smooth_normals(&pos, &[0, 1, 2]);
        for v in n {
            assert!((v[2] - 1.0).abs() < 1e-6, "нормаль {v:?} не +Z");
        }
    }

    /// Импортёр НЕ считает стадию по прогрессу: это правило клиента
    /// (`client::logic::construct::body_stage`). Бывшая `BuildStage::stage`
    /// применяла скриптовую формулу стены `1 + stage div 3` к 0-based индексу
    /// и давала порог 0.75 вместо 0.5 (вердикт N-C7) — функция удалена, а не
    /// починена, потому что потребителей у неё не осталось. Тест сторожит,
    /// чтобы её не завели заново.
    #[test]
    fn importer_has_no_progress_to_stage_rule() {
        let src = include_str!("lib.rs");
        let trap = format!("fn {}(progress", "stage");
        assert!(
            !src.contains(&trap),
            "прогресс → стадия живёт в клиенте (construct::body_stage), а не в импортёре"
        );
    }

    /// Суффиксы вариантов и материалы довесков (`ontagstates.inc:250,273`).
    #[test]
    fn build_stage_suffix_and_material() {
        assert_eq!(BuildStage::Finished.suffix(), "");
        assert_eq!(BuildStage::Under(0).suffix(), "1");
        assert_eq!(BuildStage::Under(3).suffix(), "4");
        assert_eq!(BuildStage::Ruin(0).suffix(), "_death1");
        assert_eq!(BuildStage::Ruin(1).suffix(), "_death2");
        assert_eq!(BuildStage::Under(1).child_material(), "scaffold");
        assert_eq!(BuildStage::Finished.child_material(), "detail");
        assert_eq!(BuildStage::Ruin(0).child_material(), "debris");
    }

    /// N-I2: несуществующий материал `eurmara` детали готового рынка
    /// закрывается диффузкой базового здания — `eurmar.dds`
    /// (`world-effects.md` §3.1, кадр 21.08: деталь текстурирована).
    #[test]
    fn missing_attach_material_falls_back_to_the_base_diffuse() {
        let Ok(dir) = find_game_dir(None) else {
            return;
        };
        assert!(
            text::find_material(&dir, "eurmara").is_none(),
            "материала eurmara в поставке нет — иначе фолбэк не о чем"
        );
        let child =
            load_building_child(&dir, "eurmar", BuildStage::Finished).expect("деталь рынка");
        let tex = child
            .texture_path
            .expect("деталь обязана получить текстуру базы");
        let name = tex
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        assert!(
            name.starts_with("eurmar."),
            "текстура базы eurmar, получено {name}"
        );
        // У `rusmar` деталь тоже запрашивает `eurmara` и использует общую базу `eurmar`.
        let child =
            load_building_child(&dir, "rusmar", BuildStage::Finished).expect("деталь рынка");
        assert!(child.texture_path.is_some());
    }

    /// Пасхальный материал рынков (`ontagstates.inc:122-124`): `eurmara` —
    /// только у ГОТОВЫХ `eurmar`/`rusmar`, недострой и руины у них общие.
    #[test]
    fn market_detail_material_is_easter() {
        assert_eq!(
            BuildStage::Finished.child_material_for_actor("eurmar"),
            "eurmara"
        );
        assert_eq!(
            BuildStage::Finished.child_material_for_actor("rusmar"),
            "eurmara"
        );
        // Похожие имена других рынков в условие оригинала не входят.
        for actor in ["spamar", "turmar", "ausbar", "eurgol", "eurmarket", "mar"] {
            assert_eq!(
                BuildStage::Finished.child_material_for_actor(actor),
                "detail",
                "актёр {actor} под исключение не подпадает"
            );
        }
        // Стадии и руины рынка — обычные scaffold/debris (строки 257, 286).
        assert_eq!(
            BuildStage::Under(0).child_material_for_actor("eurmar"),
            "scaffold"
        );
        assert_eq!(
            BuildStage::Under(3).child_material_for_actor("rusmar"),
            "scaffold"
        );
        assert_eq!(
            BuildStage::Ruin(1).child_material_for_actor("eurmar"),
            "debris"
        );
    }

    /// Живые файлы: вершинные цвета доезжают от `.osm` до модели окружения и
    /// правильно размножаются на дубли вершин (N-K44).
    ///
    /// Сосна — носитель (`env/pine1.osm`, 1201 вершина), барак — нет, и его
    /// `None` такая же норма, как `Some` у сосны.
    #[test]
    fn env_model_carries_vertex_colors() {
        let Ok(dir) = find_game_dir(None) else {
            return;
        };
        let pine = load_env(&dir, "pine", 0).unwrap();
        let mesh = pine.mesh_path.to_string_lossy().to_lowercase();
        assert!(mesh.ends_with("pine1.osm"), "меш сосны: {mesh}");
        let colors = pine.colors.as_ref().expect("у сосны есть вершинные цвета");
        assert_eq!(
            colors.len(),
            pine.uvs.len(),
            "цвет на каждую рендер-вершину"
        );
        assert!(
            colors.len() > 1201,
            "дубли по uv должны множить 1201 вершину"
        );
        assert!(colors.iter().all(|c| c[3] == 1.0));

        // Перенос на дубли: цвет рендер-вершины = цвет её ИСХОДНОЙ вершины.
        let raw = osm::parse(&fs::read(&pine.mesh_path).unwrap()).unwrap();
        let src = raw.colors.clone().unwrap();
        let frames: VertexFrames = raw
            .frames
            .iter()
            .map(|f| f.positions.clone())
            .collect::<Vec<_>>();
        let (_, _, _, source) = build_render_mesh_indexed(&frames, &raw.uv, &raw.tris);
        assert_eq!(source.len(), colors.len());
        for (i, &vi) in source.iter().enumerate() {
            assert_eq!(colors[i], src[vi as usize], "рендер-вершина {i}");
        }
        // Дубли действительно есть: одна исходная вершина встречается дважды.
        let mut seen = source.clone();
        seen.sort_unstable();
        seen.dedup();
        assert!(seen.len() < source.len(), "у сосны нет дублей по uv?");

        // Контроль: у здания хвоста нет, поле пустое.
        let bar = load_building(&dir, "ausbar").unwrap();
        assert_eq!(bar.colors, None);
    }

    /// Живые файлы: у готового рынка деталь просит материал `eurmara`,
    /// которого в `data/materials/*.mat` НЕТ, — с кирпича N-I2 она получает
    /// диффузку БАЗЫ `eurmar.dds` (фолбэк владельца 21.08); у обычного
    /// здания (`ausbar`) там же честный `detail.dds`
    /// (`buildings.mat:538-539`). Недострой рынка — те же леса, что у всех.
    #[test]
    fn market_child_texture_follows_easter_material() {
        let Ok(dir) = find_game_dir(None) else {
            return;
        };
        for sid in ["eurmar", "rusmar"] {
            let done = load_building_child(&dir, sid, BuildStage::Finished).unwrap();
            let mesh = done.mesh_path.to_string_lossy().to_lowercase();
            assert!(mesh.contains(&format!("{sid}a.")), "меш детали: {mesh}");
            let tex = done
                .texture_path
                .as_ref()
                .expect("материала eurmara нет — деталь берёт диффузку базы (N-I2)")
                .to_string_lossy()
                .to_lowercase();
            assert!(tex.ends_with("eurmar.dds"), "диффузка базы eurmar: {tex}");
            // Недострой рынка — обычные леса с текстурой.
            let under = load_building_child(&dir, sid, BuildStage::Under(0)).unwrap();
            assert!(under
                .texture_path
                .as_ref()
                .expect("леса рынка текстурированы")
                .to_string_lossy()
                .to_lowercase()
                .contains("scaffold"));
        }
        // Контроль: обычное здание по-прежнему получает `detail`.
        let bar = load_building_child(&dir, "ausbar", BuildStage::Finished).unwrap();
        assert!(bar
            .texture_path
            .as_ref()
            .expect("деталь барака текстурирована")
            .to_string_lossy()
            .to_lowercase()
            .contains("detail"));
    }

    /// На реальном бараке Австрии стадии стройки и руины — отдельные меши, а
    /// леса/обломки берутся из attach-актёра `ausbara` (пропуск без копии игры).
    #[test]
    fn ausbar_stage_and_child_meshes_load() {
        let Ok(dir) = find_game_dir(None) else {
            return;
        };
        // Корпус стадии 1 (недострой) и руин.
        let s1 = load_building_stage(&dir, "ausbar", BuildStage::Under(0)).unwrap();
        assert!(s1
            .mesh_path
            .to_string_lossy()
            .to_lowercase()
            .contains("ausbar1"));
        assert!(!s1.frames.is_empty());
        let ruin = load_building_stage(&dir, "ausbar", BuildStage::Ruin(0)).unwrap();
        assert!(ruin
            .mesh_path
            .to_string_lossy()
            .to_lowercase()
            .contains("ausbar_death1"));
        // Ребёнок-леса стадии 1 — из attach, материал scaffold.
        let child = load_building_child(&dir, "ausbar", BuildStage::Under(0)).unwrap();
        assert!(child
            .mesh_path
            .to_string_lossy()
            .to_lowercase()
            .contains("ausbar1a"));
        assert!(child
            .texture_path
            .as_ref()
            .unwrap()
            .to_string_lossy()
            .to_lowercase()
            .contains("scaffold"));
    }

    /// Дети ДОСТРОЕННОГО здания (`docs/spec/nature-deposits.md` §3.4, §7 п. 5):
    /// детализация `<actor>a.mesh` с материалом `detail` и анимированные
    /// `<actor>anim`/`anim2`. У угольной шахты аниматоров ДВА, у железной один
    /// — и он несёт меш и текстуру ЗОЛОТОЙ (§18.4: у нас это независимый дубль).
    #[test]
    fn mine_children_detail_and_anim() {
        let Ok(dir) = find_game_dir(None) else {
            return;
        };
        // Детализация готового здания: меш `eurgola`, материал `detail`.
        let detail = load_building_child(&dir, "eurgol", BuildStage::Finished).unwrap();
        let mesh = detail.mesh_path.to_string_lossy().to_lowercase();
        assert!(mesh.contains("eurgola"), "меш детализации: {mesh}");
        assert!(detail
            .texture_path
            .as_ref()
            .unwrap()
            .to_string_lossy()
            .to_lowercase()
            .contains("detail"));

        // Анимированные дети: eurgol — один, eurcoa — два, aushou — ни одного.
        assert_eq!(
            building_anim_sid(&dir, "eurgol", 0).as_deref(),
            Some("eurgolanim")
        );
        assert_eq!(building_anim_sid(&dir, "eurgol", 1), None);
        assert_eq!(
            building_anim_sid(&dir, "eurcoa", 0).as_deref(),
            Some("eurcoaanim")
        );
        assert_eq!(
            building_anim_sid(&dir, "eurcoa", 1).as_deref(),
            Some("eurcoaanim2")
        );
        assert_eq!(building_anim_sid(&dir, "aushou", 0), None);

        // Железная шахта: свой ассет, но меш и текстура золотой (§18.4).
        let iro = load_building_anim(&dir, "euriro", 0).unwrap();
        assert_eq!(iro.sid, "euriroanim");
        assert!(iro
            .mesh_path
            .to_string_lossy()
            .to_lowercase()
            .contains("eurgolanim"));
        assert!(iro
            .texture_path
            .as_ref()
            .unwrap()
            .to_string_lossy()
            .to_lowercase()
            .contains("eurgol"));
        // Масштаб детали — родительский, а не 0.5 из refbuildingattach.
        let parent = default_scale(&dir, RACE_BUILDINGS, "euriro");
        assert_eq!(iro.scale.xyz, parent.xyz);

        // Цикл `idle` из `.aaf` доехал: 56 кадров у подъёмника золотой шахты.
        let gol = load_building_anim(&dir, "eurgol", 0).unwrap();
        let idle = gol
            .cycles
            .iter()
            .find(|c| c.name == "idle")
            .expect("цикл idle");
        assert_eq!((idle.start, idle.end), (1, 56));
        assert!(
            gol.frames.len() >= 57,
            "кадров в .oss: {}",
            gol.frames.len()
        );

        // Лопасти мельницы — тот же механизм (баг «мельница без лопастей»).
        assert_eq!(
            building_anim_sid(&dir, "eurmil", 0).as_deref(),
            Some("eurmilanim")
        );
        assert!(!load_building_anim(&dir, "eurmil", 0)
            .unwrap()
            .frames
            .is_empty());
    }
}
