//! Текстовые форматы GSC: `.prop` / `.actor` / `.mat` (пары «ключ = значение»
//! с наследованием, для `.mat` — `refurl` и `refkey`) и `.aaf` (библиотеки анимационных циклов).
//!
//! Для M0 refurl-цепочки юнитов не разворачиваем: нужные ключи юниты задают явно,
//! отсутствие ключа компенсируется фолбэком на sid (см. `load_unit`).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::AnimCycle;

/// Все пары `ключ = значение` файла, в порядке следования.
/// Служебные строки (`section.begin`, `struct.begin`, …) пропускаются.
///
/// Закомментированные строки (`//` в начале, после отступа) — не данные
/// (кирпич N-K79): в `data/objects/units/ferry.prop:51-56` над живой коробкой
/// лежит `//CustomBoundingAABBMin.X = -1`, и без этого гейта она читалась бы
/// как значение. Никакого другого стиля комментария в `.prop` нет
/// (34 строки `//` во всём `data/objects`, ни одной `;` или `#`).
pub fn parse_kv(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("//") {
            continue;
        }
        if line.contains("section.begin")
            || line.contains("section.end")
            || line.contains("struct.begin")
            || line.contains("struct.end")
        {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim();
            let value = value.trim();
            if !key.is_empty() {
                out.push((key.to_string(), value.to_string()));
            }
        }
    }
    out
}

/// Первое значение, чей ключ равен `suffix` или оканчивается на `.suffix`
/// (без учёта регистра). Первое, а не последнее: `Items[0]` (LOD0) идёт раньше.
pub fn kv_get<'a>(kv: &'a [(String, String)], suffix: &str) -> Option<&'a str> {
    let suf = suffix.to_ascii_lowercase();
    let dotted = format!(".{suf}");
    kv.iter()
        .find(|(k, v)| {
            let k = k.to_ascii_lowercase();
            !v.is_empty() && (k == suf || k.ends_with(&dotted))
        })
        .map(|(_, v)| v.as_str())
}

/// Относительный путь из файла игры (`.\data\...`) → абсолютный в её папке.
pub fn resolve_game_path(game_dir: &Path, raw: &str) -> PathBuf {
    let norm = raw.trim().replace('\\', "/");
    let rel = norm.trim_start_matches("./");
    game_dir.join(rel)
}

/// Разбор `.aaf`: `AAF`, число циклов, затем строки `"имя",начало,конец,тип`.
/// Диапазоны кадров включительные, кадр берётся из меша по номеру.
///
/// Три особенности корпуса игры (все 246 файлов, `docs/spec/acl-lod.md` §3.9):
/// - строки, начинающиеся с `//`, — закомментированные клипы, их пропускаем
///   (6 файлов `grenadier{,bav,den,hun,pru,sax}.aaf`: цельный `attack2`
///   выключен, оставлены половинки `attack2before`/`attack2after`);
/// - число во 2-й строке равно числу НЕзакомментированных строк — расхождение
///   означает, что файл разобран не так, поэтому это ошибка, а не мелочь;
/// - диапазоны разных клипов могут совпадать (алиасы: `archer.aaf:8-9`
///   `attack0` и `attack1` — оба 130…157).
pub fn parse_aaf(text: &str) -> Result<Vec<AnimCycle>> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    match lines.next() {
        Some("AAF") => {}
        other => bail!("не .aaf: первая строка {:?}", other),
    }
    let declared: usize = lines
        .next()
        .context("нет строки с числом циклов")?
        .parse()
        .context("число циклов не разобрано")?;
    let mut cycles = Vec::new();
    for line in lines {
        if line.starts_with("//") {
            continue;
        }
        let mut parts = line.split(',').map(str::trim);
        let (Some(name), Some(start), Some(end)) = (parts.next(), parts.next(), parts.next())
        else {
            bail!("строка цикла не разобрана: {line:?}");
        };
        let cycle = AnimCycle {
            name: name.trim_matches('"').to_string(),
            start: start.parse().with_context(|| format!("start в {line:?}"))?,
            end: end.parse().with_context(|| format!("end в {line:?}"))?,
            kind: parts.next().unwrap_or("morph").to_string(),
        };
        if cycle.name.is_empty() {
            bail!("пустое имя цикла в {line:?}");
        }
        if cycle.start > cycle.end {
            bail!(
                "перевёрнутый диапазон цикла {:?}: {}…{}",
                cycle.name,
                cycle.start,
                cycle.end
            );
        }
        cycles.push(cycle);
    }
    if cycles.len() != declared {
        bail!(
            "объявлено {declared} циклов, разобрано {} — файл разобран не так",
            cycles.len()
        );
    }
    Ok(cycles)
}

/// Режим смешивания материала — `Material.BlendingMode` (перечисление
/// GLScene `TBlendingMode`). Под `data/materials` встречаются ровно четыре
/// значения: `bmOpaque` (`ref/refunit.mat:17`, `ref/refbuilding.mat:17`),
/// `bmAlphaTest50` (`ref/refbase.mat:17`, `buildings/buildings.mat:543`),
/// `bmTransparency` (`env/env.mat:572`, `:1387`, `misc/misc.mat:35`),
/// `bmAdditive` (`ref/refpfx.mat:3`) — пересчёт по всем 15 `.mat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlendingMode {
    /// Непрозрачный: ни альфа-теста, ни смешивания.
    Opaque,
    /// Альфа-тест с порогом 0.5 (сети, листва, декор).
    AlphaTest50,
    /// Обычное альфа-смешивание.
    Transparency,
    /// Аддитивное смешивание (партиклы: `ref/refpfx.mat:3`).
    Additive,
}

/// Отсечение граней — `Material.FaceCulling` (GLScene `TFaceCulling`).
/// Под `data/materials` два значения: `fcCull` (`ref/refunit.mat:18`,
/// `ref/refbuilding.mat:18`, `ref/refpfx.mat:4`) и `fcNoCull`
/// (`ref/refbase.mat:18` — двусторонние листва и декор окружения).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FaceCulling {
    /// Задние грани не рисуются.
    Cull,
    /// Рисуются обе стороны.
    NoCull,
}

/// Цвет-свойство грани (`Ambient`/`Diffuse`/`Specular`/`Emission`).
///
/// Числа `.mat` — доли единицы (`Red = 0.78125`), как в `glMaterialfv`.
/// Здесь `f32`, а не `Fx`: материал — сведения РЕНДЕРА, в симуляцию не
/// попадает (запрет float — только `crates/sim` и `crates/data`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    /// Серый цвет `v` с непрозрачностью 1 — форма всех цветов в `data/materials`
    /// (`Red = Green = Blue`, `Alpha = 1`; проверено по всем 15 `.mat` этого корня).
    pub const fn splat(v: f32) -> Self {
        Self {
            r: v,
            g: v,
            b: v,
            a: 1.0,
        }
    }
}

/// Свойства одной стороны материала: `FrontProperties` / `BackProperties`
/// (`ref/refunit.mat:81-108` и `:53-80`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FaceProperties {
    /// `Ambient` — доля цвета в тени (`ref/refunit.mat:82-86` = 0.25).
    pub ambient: Rgba,
    /// `Diffuse` — доля ламбертовой составляющей (`:88-92` = 0.78125).
    pub diffuse: Rgba,
    /// `Specular` — блик (`:100-104` = 0.5; у зданий 0,
    /// `ref/refbuilding.mat:99-103`).
    pub specular: Rgba,
    /// `Emission` — собственное свечение (`:94-98` = 0).
    pub emission: Rgba,
    /// `Shininess` — показатель блика (`:106` = 32; здания 16,
    /// `ref/refbuilding.mat:105`).
    pub shininess: u8,
}

impl Default for FaceProperties {
    /// Умолчания OpenGL (`glMaterial`): ambient 0.2, diffuse 0.8, specular и
    /// emission — 0, shininess 0. До них доходит только материал, у которого
    /// свойств нет ни у себя, ни в шаблоне: в `data/materials` это пять карт нормалей
    /// (`ref/refnormalmap.mat:2,7,12,17,22` через `ref/refnormal.mat`, где
    /// секций `*Properties` нет вовсе) и `ref/refcubemap.mat`. Все боевые
    /// материалы берут числа из шаблона.
    fn default() -> Self {
        Self {
            ambient: Rgba::splat(0.2),
            diffuse: Rgba::splat(0.8),
            specular: Rgba::splat(0.0),
            emission: Rgba::splat(0.0),
            shininess: 0,
        }
    }
}

/// Материал игры: диффузка, признак маски покраски и свойства освещения.
///
/// Поля сверх `texture`/`team_mask` заведены кирпичом N-C17a-1 под перенос
/// шейдеров (`docs/spec/shaders-plan.md` §4.1): продукты «материал × свет»
/// шейдеры оригинала считают именно из `FrontProperties`/`BackProperties`,
/// а прозрачность и отсечение — из `BlendingMode`/`FaceCulling`.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialInfo {
    /// `Material.Texture.image` (None — у материала нет картинки).
    pub texture: Option<PathBuf>,
    /// `textureformat = tfRGBA` (перечисление GLScene, значение 2): у диффузки
    /// есть альфа-маска покраски. Ровно это условие проверяет единственная
    /// точка покраски оригинала — `GetLibMaterialTextureFormat(...)=2`
    /// (`misc.script:5072`, `docs/spec/player-color.md` §5.1). Материалам без
    /// альфы в DDS авторы вручную ставят `tfDefault` (леса, обломки, сети,
    /// декор сценариев, инструмент крестьянина — §5.4).
    pub team_mask: bool,
    /// `Material.BlendingMode`; нет ни у себя, ни в шаблоне — `Opaque`.
    pub blending: BlendingMode,
    /// `Material.FaceCulling`; умолчание — `Cull`.
    pub face_culling: FaceCulling,
    /// `Material.FrontProperties`.
    pub front: FaceProperties,
    /// `Material.BackProperties`.
    pub back: FaceProperties,
    /// `MaterialOptions.moNoLighting`: материал рисуется без освещения.
    /// Под `data/materials` False у всех девяти шаблонов, где ключ вообще есть
    /// (`ref/refunit.mat:21`, `ref/refbase.mat:21`, …) — поле заведено,
    /// потому что шейдеры оригинала его читают.
    pub no_lighting: bool,
    /// `MaterialOptions.moIgnoreFog`: туман к материалу не применяется.
    /// Тоже False во всех шаблонах `data/materials` (`ref/refbase.mat:20`).
    pub ignore_fog: bool,
}

impl Default for MaterialInfo {
    fn default() -> Self {
        Self {
            texture: None,
            team_mask: false,
            blending: BlendingMode::Opaque,
            face_culling: FaceCulling::Cull,
            front: FaceProperties::default(),
            back: FaceProperties::default(),
            no_lighting: false,
            ignore_fog: false,
        }
    }
}

/// Поиск `.dds` материала по имени (см. [`find_material`]).
pub fn find_material_texture(game_dir: &Path, material: &str) -> Option<PathBuf> {
    find_material(game_dir, material).and_then(|m| m.texture)
}

/// Материал по имени: индекс `data\materials\**\*.mat` (см.
/// [`material_index`]), имя — без учёта регистра.
///
/// Материалы без картинки (шаблоны `ref/*.mat`) в индекс не попадают: имя
/// у них пустое, а искомое имя может найтись дальше по обходу — так вёл себя
/// и прежний линейный поиск.
pub fn find_material(game_dir: &Path, material: &str) -> Option<MaterialInfo> {
    material_index(game_dir)
        .get(&material.to_ascii_lowercase())
        .cloned()
}

/// Индекс материалов игры: имя в нижнем регистре → свойства.
pub type MaterialIndex = std::collections::BTreeMap<String, MaterialInfo>;

type MaterialCache = std::collections::HashMap<PathBuf, std::sync::Arc<MaterialIndex>>;
static MATERIALS: std::sync::Mutex<Option<MaterialCache>> = std::sync::Mutex::new(None);

/// Именованные материалы из `data/materials` с развёрнутыми шаблонами.
///
/// Обход `data\materials` делается один раз на процесс и на папку игры:
/// прежний `find_material` перечитывал все 15 файлов (872 секции) на КАЖДЫЙ
/// вызов, а зовут его на каждую модель. Папка игры для нас только на чтение
/// и во время работы не меняется — устареть индексу не от чего (тот же довод,
/// что у [`find_file`]).
///
/// При совпадении имён выигрывает первый по обходу — как и раньше.
pub fn material_index(game_dir: &Path) -> std::sync::Arc<MaterialIndex> {
    let key = game_dir.to_path_buf();
    let mut guard = MATERIALS.lock().unwrap_or_else(|e| e.into_inner());
    let cache = guard.get_or_insert_with(Default::default);
    if let Some(idx) = cache.get(&key) {
        return idx.clone();
    }
    let mut files = Vec::new();
    collect_files(&game_dir.join("data").join("materials"), "mat", &mut files);
    let mut index = MaterialIndex::new();
    for path in files {
        for (name, info) in parse_mat_file(game_dir, &path) {
            if name.is_empty() || info.texture.is_none() {
                continue;
            }
            index.entry(name.to_ascii_lowercase()).or_insert(info);
        }
    }
    let index = std::sync::Arc::new(index);
    cache.insert(key, index.clone());
    index
}

/// Локальные секции одного `.mat` по порядку: имя материала (`Material.Name`)
/// и свойства с развёрнутой цепочкой `refurl`/`refkey`.
pub fn parse_mat_file(game_dir: &Path, path: &Path) -> Vec<(String, MaterialInfo)> {
    resolved_mat_keys(game_dir, path)
        .map(|keys| {
            let name = key_value(&keys, "material.name")
                .unwrap_or_default()
                .to_string();
            (name, material_from_keys(game_dir, &keys))
        })
        .collect()
}

/// Секция `.mat` в плоском виде: ключи в нижнем регистре с полным путём
/// (`material.frontproperties.ambient.red`) в порядке файла.
///
/// Два синтаксиса игры сводятся здесь к одному. Шаблоны — вложенные
/// структуры (`Material : struct.begin` … `Ambient : struct.begin` …
/// `Red = 0.25`: `ref/refunit.mat:2`, `:82-83`); боевые файлы — плоские
/// строки с точками поверх `refurl`-шаблона
/// (`Material.FrontProperties.Ambient.Red`, `env/env.mat:7`). Путь
/// вложенности склеивается точками, и обе записи дают один и тот же ключ.
#[derive(Debug, Default, Clone)]
pub(crate) struct MatSection {
    /// Имя заголовка для `refkey`, отдельно от поля `Material.Name`.
    name: Option<String>,
    refurl: Option<String>,
    refkey: Option<String>,
    keys: Vec<(String, String)>,
}

impl MatSection {
    fn from_header(head: &str, tail: &str) -> Self {
        let mut section = Self {
            name: head
                .trim()
                .strip_suffix(':')
                .map(|name| name.trim().to_owned()),
            ..Self::default()
        };
        if let Some((attrs, _)) = tail
            .trim()
            .strip_prefix('{')
            .and_then(|s| s.split_once('}'))
        {
            for part in attrs.split(';') {
                let Some((key, value)) = part.split_once('=') else {
                    continue;
                };
                match key.trim() {
                    "refurl" => section.refurl = Some(value.trim().to_owned()),
                    "refkey" => section.refkey = Some(value.trim().to_owned()),
                    _ => {}
                }
            }
        }
        section
    }

    /// Непустое значение самой секции, без подстановки шаблона.
    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        key_value(&self.keys, key)
    }
}

pub(crate) fn parse_mat_sections(text: &str) -> Vec<MatSection> {
    let mut out: Vec<MatSection> = Vec::new();
    let mut cur: Option<MatSection> = None;
    let mut path: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        // `//` в `.mat` — настоящий комментарий, а не формат: из 22 таких
        // строк 21 прозаический разделитель («// winter»,
        // `buildings/buildings.mat:817`), и ровно одна похожа на ключ —
        // `//textureformat = tfDefault` (`ref/refunit.mat:36`), перебитая
        // живой строкой `:37` (`tfRGBA`). Юниты в оригинале красятся, значит
        // живёт именно `:37`.
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if let Some((head, tail)) = line.split_once("section.begin") {
            cur = Some(MatSection::from_header(head, tail));
            path.clear();
            continue;
        }
        if line.starts_with("section.end") {
            if let Some(section) = cur.take() {
                out.push(section);
            }
            path.clear();
            continue;
        }
        if line.starts_with("struct.end") {
            path.pop();
            continue;
        }
        if let Some(head) = line.strip_suffix("struct.begin") {
            path.push(
                head.trim()
                    .trim_end_matches(':')
                    .trim()
                    .to_ascii_lowercase(),
            );
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        // Пустое значение шаблона (`Name = `, `image = `) — не значение:
        // прежний разбор их тоже пропускал, и наследование не должно ими
        // затирать заданное.
        if value.is_empty() {
            continue;
        }
        let key = key.trim().to_ascii_lowercase();
        let full = if path.is_empty() {
            key
        } else {
            format!("{}.{key}", path.join("."))
        };
        if let Some(section) = cur.as_mut() {
            section.keys.push((full, value.to_string()));
        }
    }
    out
}

fn read_mat_sections(path: &Path) -> Vec<MatSection> {
    fs::read_to_string(path)
        .map(|text| parse_mat_sections(&text))
        .unwrap_or_default()
}

/// Кэшируем только разобранные документы на время одного чтения. В одном
/// `terrain/ref/reftile.mat:120–170` два разных шаблона вертикальных граней.
type TemplateCache = BTreeMap<PathBuf, Arc<[MatSection]>>;

fn resolved_mat_keys<'a>(
    game_dir: &'a Path,
    path: &Path,
) -> impl Iterator<Item = Vec<(String, String)>> + 'a {
    let sections = read_mat_sections(path);
    let mut templates = TemplateCache::new();
    (0..sections.len())
        .map(move |index| resolve_keys(game_dir, &sections, &sections[index], &mut templates, 0))
}

/// Сначала шаблон, потом собственные строки (см. [`key_value`]). Под
/// `data/materials` из 872 секций 861 ссылается только по `refurl`, 11 без
/// ссылок, `refkey` нет. Кисти ссылаются по имени в своём файле
/// (`brushes/brushes.mat:262–280`), плитки — в другом (`tiles.mat:142–149`).
fn resolve_keys(
    game_dir: &Path,
    sections: &[MatSection],
    section: &MatSection,
    templates: &mut TemplateCache,
    depth: usize,
) -> Vec<(String, String)> {
    let mut keys = Vec::new();
    // Предел против кольца в повреждённых данных. Частичный результат
    // остаётся только у текущего вызова.
    if depth < 8 && (section.refurl.is_some() || section.refkey.is_some()) {
        let external = section.refurl.as_deref().map(|url| {
            let path = resolve_game_path(game_dir, url);
            templates
                .entry(path.clone())
                .or_insert_with(|| read_mat_sections(&path).into())
                .clone()
        });
        let target = external.as_deref().unwrap_or(sections);
        // Для неоднозначных данных берём первое точное совпадение. Если
        // запрошенного имени нет, оставляем только свои поля.
        let parent = match section.refkey.as_deref() {
            Some(name) => target.iter().find(|s| s.name.as_deref() == Some(name)),
            None => target.first(),
        };
        if let Some(parent) = parent {
            keys = resolve_keys(game_dir, target, parent, templates, depth + 1);
        }
    }
    keys.extend(section.keys.iter().cloned());
    keys
}

/// Значение ключа: последнее вхождение, потому что своё перебивает шаблон.
fn key_value<'a>(keys: &'a [(String, String)], key: &str) -> Option<&'a str> {
    keys.iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn material_from_keys(game_dir: &Path, keys: &[(String, String)]) -> MaterialInfo {
    MaterialInfo {
        texture: key_value(keys, "material.texture.image").map(|v| resolve_game_path(game_dir, v)),
        team_mask: key_value(keys, "material.texture.textureformat").is_some_and(is_rgba),
        blending: key_value(keys, "material.blendingmode")
            .and_then(|v| {
                enum_token(
                    v,
                    &[
                        ("bmOpaque", BlendingMode::Opaque),
                        ("bmAlphaTest50", BlendingMode::AlphaTest50),
                        ("bmTransparency", BlendingMode::Transparency),
                        ("bmAdditive", BlendingMode::Additive),
                    ],
                )
            })
            .unwrap_or(BlendingMode::Opaque),
        face_culling: key_value(keys, "material.faceculling")
            .and_then(|v| {
                enum_token(
                    v,
                    &[
                        ("fcCull", FaceCulling::Cull),
                        ("fcNoCull", FaceCulling::NoCull),
                    ],
                )
            })
            .unwrap_or(FaceCulling::Cull),
        front: face_properties(keys, "material.frontproperties"),
        back: face_properties(keys, "material.backproperties"),
        no_lighting: flag(keys, "material.materialoptions.monolighting"),
        ignore_fog: flag(keys, "material.materialoptions.moignorefog"),
    }
}

fn face_properties(keys: &[(String, String)], prefix: &str) -> FaceProperties {
    let default = FaceProperties::default();
    FaceProperties {
        ambient: color(keys, prefix, "ambient", default.ambient),
        diffuse: color(keys, prefix, "diffuse", default.diffuse),
        specular: color(keys, prefix, "specular", default.specular),
        emission: color(keys, prefix, "emission", default.emission),
        // `Shininess` — целое 0…128 (`glMaterialf GL_SHININESS`); в данных
        // игры 8, 16 и 32, дробных нет.
        shininess: key_value(keys, &format!("{prefix}.shininess"))
            .and_then(|v| v.trim().parse::<u32>().ok())
            .map_or(default.shininess, |v| v.min(128) as u8),
    }
}

fn color(keys: &[(String, String)], prefix: &str, name: &str, default: Rgba) -> Rgba {
    let part = |channel: &str, fallback: f32| {
        key_value(keys, &format!("{prefix}.{name}.{channel}"))
            .and_then(|v| v.trim().parse::<f32>().ok())
            .unwrap_or(fallback)
    };
    Rgba {
        r: part("red", default.r),
        g: part("green", default.g),
        b: part("blue", default.b),
        a: part("alpha", default.a),
    }
}

/// `True`/`False` без учёта регистра; всё прочее — как «не задано».
fn flag(keys: &[(String, String)], key: &str) -> bool {
    key_value(keys, key).is_some_and(|v| v.trim().eq_ignore_ascii_case("True"))
}

/// Значение перечисления: первый ТОКЕН строки, который узнан таблицей.
///
/// Разбирать значение по токенам, а не целиком, заставляет опечатка
/// оригинала: `Material.BlendingMode =w bmAlphaTest50`
/// (`buildings/buildings.mat:1561`, зимняя сеть `fishnetw`) — между `=` и
/// значением затесалась `w`. Летняя `fishnet` (`buildings/buildings.mat:543`)
/// написана без опечатки и получает `bmAlphaTest50`; обе секции ссылаются на
/// одну и ту же картинку `fishnet.dds` (`:544`, `:1562`), поэтому режим у них
/// обязан совпасть. Берёт ли значение сам оригинал — не доказано (разбор
/// `.mat` в корпусе не найден), расхождение записано в
/// `docs/design/m4-shaders.md`.
fn enum_token<T: Copy>(value: &str, table: &[(&str, T)]) -> Option<T> {
    value.split_whitespace().find_map(|token| {
        table
            .iter()
            .find(|(name, _)| token.eq_ignore_ascii_case(name))
            .map(|(_, v)| *v)
    })
}

fn is_rgba(value: &str) -> bool {
    value.trim().eq_ignore_ascii_case("tfRGBA")
}

/// Рекурсивный сбор файлов с расширением `ext` (без учёта регистра).
pub fn collect_files(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        // У обычной записи тип уже известен из read_dir. Для ссылок
        // и ошибок по-прежнему проверяем каталог с переходом по ссылке.
        let directory = match entry.file_type() {
            Ok(kind) if !kind.is_symlink() => kind.is_dir(),
            _ => entry.path().is_dir(),
        };
        if directory {
            collect_files(&entry.path(), ext, out);
        } else if Path::new(&entry.file_name())
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        {
            out.push(entry.path());
        }
    }
}

/// Индекс «имя без расширения → путь» по (корень, расширение).
///
/// Зачем. `find_file` обходил `root` РЕКУРСИВНО на каждый вызов, а в
/// `data/actors` игры тысячи файлов: замер 2026-08-26 дал **118–185 мс на
/// один вызов**, и это оказалось последним источником рывков клиента —
/// `env_mesh_variants` зовёт его на каждый новый вид объекта окружения прямо
/// в кадре. Обход делается один раз на процесс и на пару (корень,
/// расширение); папка игры для нас доступна только на чтение и во время
/// работы не меняется, так что устареть индексу не от чего.
///
/// Первым в индекс попадает тот же файл, который прежде возвращал линейный
/// поиск: обход тот же, а повторное имя не перезаписывает уже найденное.
type FileIndex = std::collections::HashMap<String, PathBuf>;
type IndexSlot = Arc<OnceLock<FileIndex>>;
// Два уровня, чтобы на горячем пути искать по &Path и &str без копии ключа.
type IndexCache = std::collections::HashMap<PathBuf, std::collections::HashMap<String, IndexSlot>>;
static FILE_INDEX: LazyLock<Mutex<IndexCache>> = LazyLock::new(Mutex::default);

// Под общим замком только выбор ячейки. Обход начинается после возврата,
// а повторное обращение к той же паре ждёт только её собственный OnceLock.
fn index_slot(root: &Path, ext: &str) -> IndexSlot {
    let mut map = FILE_INDEX.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(slot) = map.get(root).and_then(|by_ext| by_ext.get(ext)) {
        return slot.clone();
    }
    map.entry(root.to_path_buf())
        .or_default()
        .entry(ext.to_ascii_lowercase())
        .or_default()
        .clone()
}

fn build_index(root: &Path, ext: &str) -> FileIndex {
    let mut all = Vec::new();
    collect_files(root, ext, &mut all);
    let mut idx = FileIndex::with_capacity(all.len());
    for path in all {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        idx.entry(stem.to_ascii_lowercase()).or_insert(path);
    }
    idx
}

/// Поиск файла `stem.ext` под `root` (рекурсивно, без учёта регистра).
pub fn find_file(root: &Path, stem: &str, ext: &str) -> Option<PathBuf> {
    let slot = index_slot(root, ext);
    let index = slot.get_or_init(|| build_index(root, ext));
    if stem.bytes().any(|b| b.is_ascii_uppercase()) {
        index.get(&stem.to_ascii_lowercase()).cloned()
    } else {
        index.get(stem).cloned()
    }
}

#[cfg(test)]
mod file_index_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// N-K79: закомментированная строка `.prop` — не данные. Точный фрагмент
    /// `data/objects/units/ferry.prop:48-58`: шесть строк `//CustomBoundingAABB*`
    /// над живой коробкой; первым значением `CustomBoundingAABBMin.X` обязано
    /// стать `-4.25`, а не `-1`.
    #[test]
    fn commented_lines_are_not_values() {
        let text = "   Static = False\n   RayCastIntersect = True\n   UseCustTransformed = True\n   //CustomBoundingAABBMin.X = -1\n   //CustomBoundingAABBMin.Y = -0.2\n   //CustomBoundingAABBMin.Z = -3.5\n   //CustomBoundingAABBMax.X = 1\n   //CustomBoundingAABBMax.Y = 1\n   //CustomBoundingAABBMax.Z = 3.5\n   CustomBoundingAABBMin.X = -4.25\n   CustomBoundingAABBMin.Y = 0\n";
        let kv = parse_kv(text);
        assert_eq!(kv.len(), 5, "шесть закомментированных строк выброшены");
        assert_eq!(kv_get(&kv, "CustomBoundingAABBMin.X"), Some("-4.25"));
        assert_eq!(
            kv_get(&kv, "CustomBoundingAABBMax.X"),
            None,
            "живой Max.X в фрагменте нет"
        );
        // И сам файл игры, если он на месте.
        let game = std::path::Path::new(r"D:\SteamLibrary\steamapps\common\Cossacks 3");
        if let Ok(ferry) = std::fs::read_to_string(game.join(r"data\objects\units\ferry.prop")) {
            let kv = parse_kv(&ferry);
            assert_eq!(
                kv_get(&kv, "CustomBoundingAABBMin.X"),
                Some("-4.25"),
                "ferry.prop:57"
            );
            assert!(kv.iter().all(|(k, _)| !k.starts_with("//")));
        }
    }

    const PROP: &str = r#"{refurl=.\data\objects\ref\refunit.prop}

mainproperty : section.begin {refurl=.\data\objects\ref\refunit.prop; refkey=mainproperty}
   CustomName = pikeman
section.end

actorproperty : section.begin
   LODActorName = pikeman
   DefaultMeshName = pikeman.mesh
section.end

materialproperty : section.begin
   Mesh[0].DefaultMaterialName = pikeman
section.end
"#;

    #[test]
    fn kv_basics() {
        let kv = parse_kv(PROP);
        assert_eq!(kv_get(&kv, "LODActorName"), Some("pikeman"));
        assert_eq!(kv_get(&kv, "DefaultMaterialName"), Some("pikeman"));
        assert_eq!(kv_get(&kv, "defaultmeshname"), Some("pikeman.mesh"));
        assert_eq!(kv_get(&kv, "Nope"), None);
        // строки section.begin с refurl= не должны попадать в пары
        assert!(kv.iter().all(|(k, _)| !k.contains("section")));
    }

    #[test]
    fn game_path_resolution() {
        let p = resolve_game_path(Path::new(r"C:\game"), r".\data\actors\units\pikeman.oss");
        assert_eq!(
            p,
            Path::new(r"C:\game").join("data/actors/units/pikeman.oss")
        );
    }

    #[test]
    fn aaf_parsing() {
        let text = "AAF\r\n2\r\n\"walk\",1,24,morph\r\n\"death\",80,134,morph\r\n";
        let cycles = parse_aaf(text).unwrap();
        assert_eq!(cycles.len(), 2);
        assert_eq!(cycles[0].name, "walk");
        assert_eq!(cycles[0].start, 1);
        assert_eq!(cycles[0].end, 24);
        assert_eq!(cycles[1].kind, "morph");
        assert!(parse_aaf("не aaf").is_err());
    }

    /// Закомментированная строка — не цикл (раскладка `grenadier.aaf`:
    /// объявлено 2, третья строка выключена автором).
    #[test]
    fn aaf_skips_commented_clips() {
        let text = "AAF\r\n2\r\n\"attack2before\",630,663,morph\r\n\
                    \"attack2after\",664,679,morph\r\n//\"attack2\",630,679,morph\r\n";
        let cycles = parse_aaf(text).unwrap();
        assert_eq!(cycles.len(), 2);
        assert!(cycles.iter().all(|c| c.name != "attack2"));
        assert!(cycles.iter().all(|c| !c.name.starts_with("//")));
    }

    /// Счётчик во 2-й строке — контрольная сумма разбора, а не украшение.
    #[test]
    fn aaf_count_mismatch_is_error() {
        let err = parse_aaf("AAF\r\n3\r\n\"walk\",1,24,morph\r\n").unwrap_err();
        assert!(
            err.to_string().contains("объявлено 3"),
            "неожиданная ошибка: {err}"
        );
    }

    #[test]
    fn aaf_reversed_range_is_error() {
        assert!(parse_aaf("AAF\r\n1\r\n\"walk\",24,1,morph\r\n").is_err());
    }

    /// Опечатка оригинала `"walk_"` (`swordsmansco.aaf:5`) остаётся в списке
    /// как есть: импортёр данные не чинит. Настоящий `walk` лежит строкой 10
    /// того же файла, и поиск по ТОЧНОМУ имени берёт именно его — опечатка
    /// не затеняет цикл и не ломает разбор (N-R3-e).
    #[test]
    fn aaf_keeps_original_typo_names() {
        let text = "AAF\r\n2\r\n\"walk_\",143,166,morph\r\n\"walk\",1,24,morph\r\n";
        let cycles = parse_aaf(text).unwrap();
        assert_eq!(cycles.len(), 2);
        assert_eq!(cycles[0].name, "walk_");
        assert_eq!((cycles[0].start, cycles[0].end), (143, 166));
        let walk = cycles.iter().find(|c| c.name == "walk").expect("есть walk");
        assert_eq!((walk.start, walk.end), (1, 24));
    }

    /// Вложенный синтаксис шаблона (`ref/refunit.mat:2,81-107`).
    const NESTED_MAT: &str = r#"section.begin
   Material : struct.begin
      Name = probe
      BlendingMode = bmAlphaTest50
      FaceCulling = fcNoCull
      MaterialOptions : struct.begin
         moIgnoreFog = False
         moNoLighting = True
      struct.end
      Texture : struct.begin
         //textureformat = tfDefault
         textureformat = tfRGBA
         image = .\data\materials\units\probe.dds
      struct.end
      FrontProperties : struct.begin
         Ambient : struct.begin
            Red = 0.25
            Green = 0.25
            Blue = 0.25
            Alpha = 1
         struct.end
         Shininess = 32
      struct.end
   struct.end
section.end
"#;

    /// Тот же материал плоскими override-строками (`env/env.mat:1-10`).
    const FLAT_MAT: &str = r#"section.begin
   Material.Name = probe
   Material.BlendingMode = bmAlphaTest50
   Material.FaceCulling = fcNoCull
   Material.MaterialOptions.moIgnoreFog = False
   Material.MaterialOptions.moNoLighting = True
   Material.Texture.textureformat = tfRGBA
   Material.Texture.image = .\data\materials\units\probe.dds
   Material.FrontProperties.Ambient.Red = 0.25
   Material.FrontProperties.Ambient.Green = 0.25
   Material.FrontProperties.Ambient.Blue = 0.25
   Material.FrontProperties.Ambient.Alpha = 1
   Material.FrontProperties.Shininess = 32
section.end
"#;

    /// Оба синтаксиса `.mat` читаются в одни и те же свойства.
    #[test]
    fn mat_nested_and_flat_syntax_agree() {
        let game = Path::new(".");
        let nested = parse_mat_sections(NESTED_MAT);
        let flat = parse_mat_sections(FLAT_MAT);
        assert_eq!(nested.len(), 1);
        assert_eq!(flat.len(), 1);
        let a = material_from_keys(game, &nested[0].keys);
        let b = material_from_keys(game, &flat[0].keys);
        assert_eq!(a, b);
        assert_eq!(a.blending, BlendingMode::AlphaTest50);
        assert_eq!(a.face_culling, FaceCulling::NoCull);
        assert!(a.no_lighting && !a.ignore_fog);
        assert!(
            a.team_mask,
            "живая строка textureformat перебила закомментированную"
        );
        assert_eq!(a.front.ambient.r, 0.25);
        assert_eq!(a.front.shininess, 32);
        // Своего `BackProperties` ни у одного из двух нет — умолчания OpenGL.
        assert_eq!(a.back, FaceProperties::default());
        assert_eq!(key_value(&nested[0].keys, "material.name"), Some("probe"));
    }

    /// Опечатка оригинала `BlendingMode =w bmAlphaTest50`
    /// (`buildings/buildings.mat:1561`, зимняя сеть) не теряет значение.
    #[test]
    fn mat_blending_survives_the_original_typo() {
        let section = &parse_mat_sections(
            "section.begin\n   Material.BlendingMode =w bmAlphaTest50\nsection.end\n",
        )[0];
        let info = material_from_keys(Path::new("."), &section.keys);
        assert_eq!(info.blending, BlendingMode::AlphaTest50);
        // Мусор без узнаваемого токена значением не становится — остаётся
        // умолчание (и, в живом файле, значение шаблона).
        let broken = &parse_mat_sections(
            "section.begin\n   Material.BlendingMode = bmWhatever\nsection.end\n",
        )[0];
        assert_eq!(
            material_from_keys(Path::new("."), &broken.keys).blending,
            BlendingMode::Opaque
        );
    }

    /// Ключ секции перебивает ключ шаблона, потому что берётся последнее
    /// вхождение (`resolve_keys` кладёт свои строки после шаблонных).
    #[test]
    fn mat_own_key_wins_over_template() {
        let keys = vec![
            ("material.blendingmode".to_string(), "bmOpaque".to_string()),
            (
                "material.blendingmode".to_string(),
                "bmTransparency".to_string(),
            ),
        ];
        assert_eq!(
            key_value(&keys, "material.blendingmode"),
            Some("bmTransparency")
        );
        assert_eq!(
            material_from_keys(Path::new("."), &keys).blending,
            BlendingMode::Transparency
        );
    }

    #[test]
    fn mat_named_templates_are_independent_of_order_and_cache() {
        let game = std::env::temp_dir().join(format!("mat-names-{}", std::process::id()));
        fs::create_dir(&game).unwrap();
        let path = game.join("materials.mat");
        let templates = game.join("templates.mat");
        // brushes/brushes.mat:109–155, terrain/tiles/tiles.mat:142–149.
        let first =
            "first: section.begin\nMaterial.FrontProperties.Diffuse.Alpha = 0.2\nsection.end\n";
        let second =
            "second : section.begin\nMaterial.FrontProperties.Diffuse.Alpha = 0.5\nsection.end\n";
        fs::write(
            &path,
            r"section.begin {refurl=.\templates.mat; refkey=second}
Material.Name = a
section.end
section.begin {refkey = first ; refurl = .\templates.mat }
Material.Name = b
section.end
section.begin {refurl=.\templates.mat; refkey=second}
Material.Name = c
Material.FrontProperties.Diffuse.Alpha =
section.end",
        )
        .unwrap();
        for contents in [format!("{first}{second}"), format!("{second}{first}")] {
            fs::write(&templates, contents).unwrap();
            let parsed = parse_mat_file(&game, &path);
            let alphas: Vec<_> = parsed
                .iter()
                .map(|(name, m)| (name.as_str(), m.front.diffuse.a))
                .collect();
            assert_eq!(alphas, [("a", 0.5), ("b", 0.2), ("c", 0.5)]);
        }
        fs::remove_file(templates).unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_dir(game).unwrap();
    }

    #[test]
    fn mat_broken_references_keep_local_fields_and_allow_retry() {
        let game = std::env::temp_dir().join(format!("mat-broken-{}", std::process::id()));
        fs::create_dir(&game).unwrap();
        let path = game.join("materials.mat");
        let templates = game.join("templates.mat");
        fs::write(
            &path,
            r"base:section.begin
Material.Name = other
Material.BlendingMode = bmAdditive
section.end
base : section.begin
Material.BlendingMode = bmTransparency
section.end
section.begin {refkey=base}
Material.Name = duplicate
section.end
section.begin {refkey=Base}
Material.Name = case
section.end
section.begin {refkey=other}
Material.Name = missing
section.end
section.begin {refurl=templates.mat; refkey=base}
Material.Name = external
section.end
loop1: section.begin {refkey=loop2}
Material.Name = one
section.end
loop2: section.begin {refkey=loop1}
Material.Name = two
section.end",
        )
        .unwrap();
        for contents in [
            None,
            Some("foreign: section.begin\nMaterial.BlendingMode = bmAdditive\nsection.end"),
        ] {
            if let Some(text) = contents {
                fs::write(&templates, text).unwrap();
            }
            let parsed = parse_mat_file(&game, &path);
            assert_eq!(parsed.len(), 8);
            assert_eq!(parsed[2].1.blending, BlendingMode::Additive);
            for (entry, name) in parsed[3..]
                .iter()
                .zip(["case", "missing", "external", "one", "two"])
            {
                assert_eq!(entry.0, name);
                assert_eq!(entry.1.blending, BlendingMode::Opaque);
            }
        }
        fs::write(
            &templates,
            "base: section.begin\nMaterial.BlendingMode = bmTransparency\nsection.end",
        )
        .unwrap();
        assert_eq!(
            parse_mat_file(&game, &path)[5].1.blending,
            BlendingMode::Transparency
        );
        fs::remove_file(templates).unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_dir(game).unwrap();
    }

    #[test]
    fn mat_installed_brushes_inherit_both_faces() {
        let Ok(game) = crate::find_game_dir(None) else {
            return;
        };
        let brushes = parse_mat_file(&game, &game.join("data/brushes/brushes.mat"));
        assert_eq!(brushes.len(), 22);
        // brushes/brushes.mat:1–155 — четыре шаблона без имени и картинки
        // (пустые Name и image на :3,29). На :157–260 и :262–287 — 14 + 4.
        assert!(brushes[..4]
            .iter()
            .all(|(name, m)| name.is_empty() && m.texture.is_none()));
        assert_eq!(
            brushes
                .iter()
                .filter(|(name, m)| !name.is_empty() && m.texture.is_some())
                .count(),
            18
        );
        let brush = |name: &str| &brushes.iter().find(|(key, _)| key == name).unwrap().1;
        // brushes/brushes.mat:1–107,262–287.
        for (name, alpha) in [
            ("stretch.brush.move.arrow", 0.6),
            ("stretch.brush.square", 0.45),
            ("stretch.target.attack.arrow", 0.6),
            ("stretch.arrow", 0.175),
        ] {
            let m = brush(name);
            let white = Rgba {
                a: alpha,
                ..Rgba::splat(1.0)
            };
            assert_eq!(m.front.diffuse, white, "{name}");
            assert_eq!(m.back.diffuse, white, "{name}");
            assert_eq!(m.blending, BlendingMode::Transparency);
            assert_eq!(m.face_culling, FaceCulling::NoCull);
            assert!(m.ignore_fog && m.no_lighting);
            assert_eq!(
                m.texture,
                Some(game.join(format!("data/brushes/textures/stretch/{name}.dds")))
            );
        }
        // brushes/brushes.mat:109–164,184–187,199–206,257–260.
        let enemy = brush("highlight.enemy");
        assert_eq!(
            enemy.texture,
            Some(game.join("data/brushes/textures/highlight.enemy.dds"))
        );
        assert_eq!(
            enemy.front.diffuse,
            Rgba {
                r: 1.0,
                g: 0.5647,
                b: 0.40392,
                a: 0.35
            }
        );
        assert_eq!(
            enemy.back.diffuse,
            Rgba {
                a: 0.2,
                ..Rgba::splat(1.0)
            }
        );
        assert_eq!(enemy.blending, BlendingMode::Transparency);
        let hover = brush("highlight.enemy.hover");
        assert_eq!(hover.texture, enemy.texture);
        let selection = brush("selection.enemy");
        assert_eq!(hover.blending, BlendingMode::Additive);
        assert_eq!(selection.blending, BlendingMode::Transparency);
        for m in [hover, selection] {
            let white = Rgba {
                a: 0.5,
                ..Rgba::splat(1.0)
            };
            assert_eq!(m.front.diffuse, white);
            assert_eq!(m.back.diffuse, white);
        }
        assert_eq!(
            brush("selection.friend").front.diffuse,
            Rgba {
                r: 1.0,
                g: 0.9451,
                b: 0.713725,
                a: 0.65
            }
        );
    }

    #[test]
    fn mat_installed_tiles_keep_distinct_projection_keys() {
        let Ok(game) = crate::find_game_dir(None) else {
            return;
        };
        let path = game.join("data/terrain/tiles/tiles.mat");
        // terrain/tiles/tiles.mat:2–5,142–149,218–221, terrain/ref/reftile.mat:1–49,110–170.
        let expected = [
            ("grass1", "alpha", "1", "tmmUser", "1", "0", "0"),
            (
                "rock1vf",
                "alphavert",
                "0.125",
                "tmmEyeLinear",
                "1",
                "0",
                "1",
            ),
            (
                "rock1vs",
                "alphavert",
                "0.125",
                "tmmEyeLinear",
                "0",
                "1",
                "1",
            ),
            ("sand1s", "alpha", "1", "tmmUser", "1", "0", "0"),
        ];
        for _ in 0..2 {
            let keys: Vec<_> = resolved_mat_keys(&game, &path).collect();
            assert_eq!(keys.len(), 253);
            for (index, (name, texture, scale, mode, sx, sy, tz)) in
                [0, 35, 36, 54].into_iter().zip(expected)
            {
                let value = |key| key_value(&keys[index], key).unwrap();
                assert_eq!(value("material.name"), name);
                assert_eq!(value("material.texture2name"), texture, "{name}");
                assert_eq!(value("material.texturescale.x"), scale, "{name}");
                assert_eq!(value("material.texture.mappingmode"), mode, "{name}");
                assert_eq!(
                    value("material.texture.mappingscoordinates.x"),
                    sx,
                    "{name}"
                );
                assert_eq!(
                    value("material.texture.mappingscoordinates.y"),
                    sy,
                    "{name}"
                );
                assert_eq!(
                    value("material.texture.mappingtcoordinates.z"),
                    tz,
                    "{name}"
                );
            }
        }
    }

    #[test]
    fn mat_installed_libraries_keep_local_names_and_paths() {
        let Ok(game) = crate::find_game_dir(None) else {
            return;
        };
        let read = |path: &str| parse_mat_file(&game, &game.join(path));
        // terrain/decals/decals.mat:1–30,79–112.
        let decals = read("data/terrain/decals/decals.mat");
        let field = &decals
            .iter()
            .find(|(name, _)| name == "envfieldd")
            .unwrap()
            .1;
        assert_eq!(
            field.texture,
            Some(game.join("data/terrain/decals/env/envfieldd.dds"))
        );
        assert_eq!(field.blending, BlendingMode::Transparency);
        assert_eq!(field.face_culling, FaceCulling::Cull);
        assert!(field.ignore_fog);
        assert_eq!(field.front.diffuse, Rgba::splat(0.78125));
        // water/water.mat:1–39.
        let water = read("data/water/water.mat");
        assert_eq!(water.len(), 2);
        assert_eq!(water[0].0, "DiffuseWaves0");
        assert_eq!(water[1].0, "DiffuseWaves2");
        assert_eq!(
            water[1].1.texture,
            Some(game.join("data/water/textures/diffusewaves2.bmp"))
        );
        assert_eq!(water[1].1.face_culling, FaceCulling::Cull);
        // materials/env/env.mat:694–697, terrain/tiles/tiles.mat:904–907.
        for (library, image) in [
            (
                "data/materials/env/env.mat",
                "data/materials/env/desert1.dds",
            ),
            (
                "data/terrain/tiles/tiles.mat",
                "data/terrain/tiles/textures/desert1.dds",
            ),
        ] {
            let mats = read(library);
            let desert = &mats.iter().find(|(name, _)| name == "desert1").unwrap().1;
            assert_eq!(desert.texture, Some(game.join(image)));
        }
    }
}
