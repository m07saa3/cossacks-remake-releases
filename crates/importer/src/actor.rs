//! Структурный разбор `.prop`/`.actor`: выбор варианта/LOD меша
//! (спека `docs/spec/acl-lod.md` §4) и композиция `autochildrenproperty`
//! (спека `docs/spec/cavalry-actor.md` §6.1).
//!
//! float здесь разрешён: importer не входит в детерминированное ядро.
//!
//! # Плоский вид
//!
//! [`flatten`] разворачивает блочный текст GSC в список `(путь, значение)` с
//! разрешёнными индексами: `struct.begin`/`struct.end` со стеком,
//! `[N]`/`[*]` (следующий свободный), точечные пути `a.b[0].c = v`. Ключи
//! приводятся к нижнему регистру, значения — как есть.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::text::resolve_game_path;

/// Убрать хвостовой комментарий `//` (в файлах игры `//` — только комментарий:
/// пути пишутся через `.\`, обратными слэшами).
fn strip_comment(line: &str) -> &str {
    match line.find("//") {
        Some(i) => &line[..i],
        None => line,
    }
}

/// Атрибут наследования на заголовке блока:
/// `[*] : struct.begin {refurl=<файл>; refkey=<путь от корня секции>}`.
/// Оба поля необязательны: `{refkey=.idle}` — ссылка внутрь СВОЕГО файла
/// (`refunit.acl:39`), `{refurl=…hardhorse.acl}` на `section.begin` — база
/// всего файла (`hardhorsetatar.acl:1`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeRef {
    pub refurl: Option<String>,
    pub refkey: Option<String>,
}

/// Разворот блочного текста в `(путь_в_нижнем_регистре, значение)`.
///
/// Индексы `[*]` заменяются на «следующий свободный» в рамках своего
/// list-path; явные `[N]` двигают счётчик до `N+1`. Внешняя `section.begin`
/// без метки заводит пустой уровень (корректно снимается `section.end`).
pub fn flatten(text: &str) -> Vec<(String, String)> {
    flatten_full(text).0
}

/// Плоский вид блочного текста: пары `(путь, значение)` в порядке файла плюс
/// атрибуты наследования узлов (`путь узла`, [`NodeRef`]).
pub type FlatDoc = (Vec<(String, String)>, Vec<(String, NodeRef)>);

/// То же, что [`flatten`], плюс атрибуты `{refurl=…; refkey=…}` заголовков
/// блоков: путь узла → [`NodeRef`]. Путь пустой строкой — заголовок секции
/// файла (файловое наследование `.acl`/`.actor`). Нужен разбору `.acl`, где
/// половина записей — ссылки на `refunit.acl`/`refspeed.acl`.
pub fn flatten_full(text: &str) -> FlatDoc {
    let mut out = Vec::new();
    let mut refs: Vec<(String, NodeRef)> = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut counters: HashMap<String, u32> = HashMap::new();
    for raw in text.lines() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        // Файловое наследование первой строки `{refurl=...}` — не уровень.
        if line.starts_with('{') {
            continue;
        }
        let is_end = line.contains("struct.end") || line.contains("section.end");
        if is_end {
            stack.pop();
            continue;
        }
        let is_begin = line.contains("struct.begin") || line.contains("section.begin");
        if is_begin {
            let head = line
                .split("struct.begin")
                .next()
                .unwrap_or("")
                .split("section.begin")
                .next()
                .unwrap_or("");
            let mut label = head.trim();
            if let Some(p) = label.rfind(':') {
                label = label[..p].trim();
            }
            let resolved = if label.is_empty() {
                String::new()
            } else {
                resolve(current_prefix(&stack), label, &mut counters)
            };
            if let Some(node_ref) = node_ref(line) {
                refs.push((resolved.clone(), node_ref));
            }
            stack.push(resolved);
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim();
            let value = value.trim();
            if key.is_empty() {
                continue;
            }
            let path = resolve(current_prefix(&stack), key, &mut counters);
            out.push((path, value.to_string()));
        }
    }
    (out, refs)
}

/// `{refurl=.\data\...\refunit.acl; refkey=.default}` из заголовка блока.
/// Значения не приводятся к нижнему регистру здесь: путь чувствителен к
/// файловой системе, а `refkey` нормализует вызывающий.
fn node_ref(line: &str) -> Option<NodeRef> {
    let open = line.find('{')?;
    let inner = line[open + 1..].trim_end().trim_end_matches('}');
    let mut out = NodeRef::default();
    for part in inner.split(';') {
        let part = part.trim();
        if let Some(v) = part.strip_prefix("refurl=") {
            out.refurl = Some(v.trim().to_string());
        } else if let Some(v) = part.strip_prefix("refkey=") {
            out.refkey = Some(v.trim().to_string());
        }
    }
    (out.refurl.is_some() || out.refkey.is_some()).then_some(out)
}

/// Глубочайший непустой путь стека — префикс текущего уровня.
fn current_prefix(stack: &[String]) -> &str {
    stack
        .iter()
        .rev()
        .find(|s| !s.is_empty())
        .map(String::as_str)
        .unwrap_or("")
}

/// Полный путь из префикса и относительного ключа (нижний регистр); замена
/// `[*]` на счётчик; продвижение счётчиков по явным `[N]`.
fn resolve(parent: &str, key: &str, counters: &mut HashMap<String, u32>) -> String {
    let key = key.to_ascii_lowercase();
    let mut path = if parent.is_empty() {
        key
    } else if key.starts_with('[') {
        format!("{parent}{key}")
    } else {
        format!("{parent}.{key}")
    };
    while let Some(pos) = path.find("[*]") {
        let list_path = path[..pos].to_string();
        let idx = *counters.get(&list_path).unwrap_or(&0);
        path = format!("{}[{}]{}", list_path, idx, &path[pos + 3..]);
    }
    bump(&path, counters);
    path
}

/// Для каждого сегмента `[N]` поднять счётчик его list-path до `N+1`.
fn bump(path: &str, counters: &mut HashMap<String, u32>) {
    let bytes = path.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'[' {
            if let Some(close) = path[i + 1..].find(']') {
                let inner = &path[i + 1..i + 1 + close];
                if let Ok(n) = inner.parse::<u32>() {
                    let list_path = path[..i].to_string();
                    let e = counters.entry(list_path).or_insert(0);
                    *e = (*e).max(n + 1);
                }
                i = i + 1 + close + 1;
                continue;
            }
        }
        i += 1;
    }
}

/// Первое значение, чей путь равен `suffix` или оканчивается на `.suffix`
/// (нижний регистр). Первое, а не последнее: `Mesh[0].DefaultMaterialName`
/// (родитель) идёт раньше конской `DefaultMaterialName`.
pub fn get<'a>(flat: &'a [(String, String)], suffix: &str) -> Option<&'a str> {
    let suf = suffix.to_ascii_lowercase();
    let dotted = format!(".{suf}");
    flat.iter()
        .find(|(k, v)| !v.is_empty() && (*k == suf || k.ends_with(&dotted)))
        .map(|(_, v)| v.as_str())
}

/// Уровень детализации внутри варианта: меш и `DistanceMax` (умолчание 150 из
/// `refobj.actor:95`; `DistanceMin` не нужен для выбора).
#[derive(Debug, Clone)]
pub struct Lod {
    pub index: u32,
    pub mesh_rel: String,
    pub dist_max: f32,
}

/// Вариант объекта (`ActorList.Items[i]`): имя меша и его LOD-уровни.
#[derive(Debug, Clone)]
pub struct ActorItem {
    pub index: u32,
    pub name: String,
    pub lods: Vec<Lod>,
}

/// Накопитель одного LOD при разборе: (меш, DistanceMax).
type LodAccum = (Option<String>, Option<f32>);
/// Накопитель одного варианта: (имя, LOD-уровни по индексу).
type ItemAccum = (Option<String>, BTreeMap<u32, LodAccum>);

/// Разбор `ActorList.Items[*]` из плоского вида. Пустой, если у актёра нет
/// `ActorList` (тогда вызывающий откатывается на первый `MeshObjects`).
pub fn actor_items(flat: &[(String, String)]) -> Vec<ActorItem> {
    // item_index -> (name, lod_index -> (mesh, dist_max))
    let mut items: BTreeMap<u32, ItemAccum> = BTreeMap::new();
    for (path, value) in flat {
        let Some(rest) = path.strip_prefix("actorlist.items[") else {
            continue;
        };
        let Some(close) = rest.find(']') else {
            continue;
        };
        let Ok(item_idx) = rest[..close].parse::<u32>() else {
            continue;
        };
        let tail = &rest[close + 1..]; // ".name" / ".lodlist.items[..]..."
        let entry = items.entry(item_idx).or_default();
        if tail == ".name" {
            entry.0 = Some(value.clone());
        } else if let Some(lod_rest) = tail.strip_prefix(".lodlist.items[") {
            let Some(lclose) = lod_rest.find(']') else {
                continue;
            };
            let Ok(lod_idx) = lod_rest[..lclose].parse::<u32>() else {
                continue;
            };
            let lod_tail = &lod_rest[lclose + 1..];
            let lod = entry.1.entry(lod_idx).or_default();
            if lod_tail == ".meshobjects.loadfromfile" {
                lod.0 = Some(value.clone());
            } else if lod_tail == ".distancemax" {
                lod.1 = value.trim().parse::<f32>().ok();
            }
        }
    }
    items
        .into_iter()
        .map(|(index, (name, lods))| ActorItem {
            index,
            name: name.unwrap_or_default(),
            lods: lods
                .into_iter()
                .filter_map(|(lidx, (mesh, dist))| {
                    mesh.map(|m| Lod {
                        index: lidx,
                        mesh_rel: m,
                        dist_max: dist.unwrap_or(150.0),
                    })
                })
                .collect(),
        })
        .collect()
}

/// Число треугольников из заголовка меша (для страховки выбора LOD): `.osm`
/// поле со смещения 32, `.oss` — со смещения 16. None — файл не читается.
pub fn mesh_tri_count(path: &Path) -> Option<i64> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    let off = match ext.as_str() {
        "osm" => 32,
        "oss" => 16,
        _ => return None,
    };
    let mut f = File::open(path).ok()?;
    let mut buf = [0u8; 36];
    f.read_exact(&mut buf).ok()?;
    let n = i32::from_le_bytes(buf[off..off + 4].try_into().ok()?);
    Some(n as i64)
}

/// Число кадров из заголовка меша: `.oss` — поле со смещения 0,
/// `.osm` — со смещения 40 (10-й i32 после магии `IDP2`, `FORMAT.md`).
/// None — файл не читается или расширение чужое. Нужен, чтобы проверять,
/// что диапазоны клипов `.aaf` укладываются в кадры модели.
pub fn mesh_frame_count(path: &Path) -> Option<u32> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    let off = match ext.as_str() {
        "osm" => 40,
        "oss" => 0,
        _ => return None,
    };
    let mut f = File::open(path).ok()?;
    let mut buf = [0u8; 44];
    f.read_exact(&mut buf).ok()?;
    let n = i32::from_le_bytes(buf[off..off + 4].try_into().ok()?);
    u32::try_from(n).ok()
}

/// Число кадров списка жёстких трансформаций `.tlf`
/// (`TransformationFrameList.LoadFromFile` у актёра). Формат — ТЕКСТ, две
/// строки на кадр: `x y z` смещения и `x y z w` кватерниона; поэтому кадров
/// ровно половина непустых строк. В игре таких файлов 10 (все корабли, паром,
/// рыбацкая лодка и буй порта), и все десять побайтово ОДИН И ТОТ ЖЕ файл
/// (одинаковый md5) — качка на волне, 281 кадр. Их `.aaf` адресует именно эти
/// кадры, а не кадры меша: у корпуса `.osm` кадр один.
pub fn tlf_frame_count(path: &Path) -> Option<u32> {
    u32::try_from(crate::tlf::read(path).ok()?.len()).ok()
}

/// Лучший LOD варианта: наибольший `DistanceMax`; при равенстве — больше
/// треугольников (`.osm`/`.oss` заголовок), затем больший индекс (спека §4.3,
/// §8.1). Возвращает относительный путь меша.
pub fn best_lod<'a>(game_dir: &Path, item: &'a ActorItem) -> Option<&'a Lod> {
    item.lods.iter().max_by(|a, b| {
        a.dist_max
            .partial_cmp(&b.dist_max)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                let ta = mesh_tri_count(&resolve_game_path(game_dir, &a.mesh_rel)).unwrap_or(0);
                let tb = mesh_tri_count(&resolve_game_path(game_dir, &b.mesh_rel)).unwrap_or(0);
                ta.cmp(&tb)
            })
            .then(a.index.cmp(&b.index))
    })
}

/// Абсолютный путь визуального меша объекта: вариант по имени
/// `DefaultMeshName` (иначе индекс 0), внутри — лучший LOD.
pub fn select_mesh(
    game_dir: &Path,
    flat: &[(String, String)],
    default_mesh: Option<&str>,
) -> Option<PathBuf> {
    let items = actor_items(flat);
    if items.is_empty() {
        // Актёр без ActorList — старый плоский путь.
        return get(flat, "MeshObjects.LoadFromFile").map(|rel| resolve_game_path(game_dir, rel));
    }
    let want = default_mesh.map(|s| s.to_ascii_lowercase());
    let item = want
        .as_deref()
        .and_then(|w| items.iter().find(|it| it.name.eq_ignore_ascii_case(w)))
        .or_else(|| items.iter().find(|it| it.index == 0))
        .or_else(|| items.first())?;
    let lod = best_lod(game_dir, item)?;
    Some(resolve_game_path(game_dir, &lod.mesh_rel))
}

/// Абсолютный путь меша конкретного варианта по имени (стадии стройки/руины
/// зданий: `<sid>1.mesh`, `<sid>_death1.mesh`). None — варианта нет.
pub fn select_named_mesh(
    game_dir: &Path,
    flat: &[(String, String)],
    variant: &str,
) -> Option<PathBuf> {
    let items = actor_items(flat);
    let item = items
        .iter()
        .find(|it| it.name.eq_ignore_ascii_case(variant))?;
    let lod = best_lod(game_dir, item)?;
    Some(resolve_game_path(game_dir, &lod.mesh_rel))
}

/// Ребёнок из `autochildrenproperty`: sid объекта-ребёнка, материал,
/// назначенный родителем, и список его мешей-ВАРИАНТОВ (если их больше
/// одного).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChildDecl {
    pub base_name: String,
    pub material: String,
    /// `Children[i].Mesh[k]` — варианты меша ребёнка в порядке файла. Пусто
    /// или один элемент — обычный ребёнок с единственным мешем (конь, колесо,
    /// парус). Несколько — переключаемый набор: так устроен ТОЛЬКО инструмент
    /// крестьянина (`peaaus.prop:29-38`, восемь `pea*.prop` на всю игру), и
    /// движок выбирает вариант `SetGameObjectActorIndex` по имени анимации
    /// (`_unit_ManagePeasantAttach`, unit.script:6981-7019).
    pub meshes: Vec<String>,
}

/// Дети из `autochildrenproperty.Mesh[0].Children[*]` в порядке файла
/// (`docs/spec/cavalry-actor.md §9`): конь, колёса, паруса, инструмент.
pub fn child_decls(flat: &[(String, String)]) -> Vec<ChildDecl> {
    // idx -> (BaseName, DefaultMaterialName, Mesh[k] по индексу)
    type Accum = (Option<String>, Option<String>, BTreeMap<u32, String>);
    let mut children: BTreeMap<u32, Accum> = BTreeMap::new();
    for (path, value) in flat {
        let Some(rest) = path.strip_prefix("autochildrenproperty.mesh[0].children[") else {
            continue;
        };
        let Some(close) = rest.find(']') else {
            continue;
        };
        let Ok(idx) = rest[..close].parse::<u32>() else {
            continue;
        };
        let tail = &rest[close + 1..];
        let entry = children.entry(idx).or_default();
        if tail == ".basename" {
            entry.0 = Some(value.clone());
        } else if tail == ".defaultmaterialname" {
            entry.1 = Some(value.clone());
        } else if let Some(mesh_rest) = tail.strip_prefix(".mesh[") {
            if let Some(mclose) = mesh_rest.find(']') {
                if mesh_rest[mclose + 1..].is_empty() {
                    if let Ok(k) = mesh_rest[..mclose].parse::<u32>() {
                        entry.2.insert(k, value.clone());
                    }
                }
            }
        }
    }
    children
        .into_values()
        .filter_map(|(base, mat, meshes)| {
            // Пустой `BaseName` — это шаблон `refunit.prop:305` (Enabled=False),
            // а не настоящий ребёнок: у некомпозитных юнитов он приходит по
            // refurl. Настоящие композиты перекрывают его своим именем.
            base.filter(|b| !b.is_empty()).map(|b| ChildDecl {
                base_name: b,
                material: mat.unwrap_or_default(),
                meshes: meshes.into_values().collect(),
            })
        })
        .collect()
}

/// Плоский вид `.prop` с разворотом файлового `{refurl=...}` первой строки:
/// значения самого файла перекрывают родительские (алжирские здания берут
/// `LODActorName` из `turaca.prop`, спека §4.3 шаг 1). Глубина ≤ 1 на всех
/// 1285 `.prop`, но допускаем цепочку с ограничением.
pub fn flatten_prop_with_refurl(game_dir: &Path, path: &Path) -> Vec<(String, String)> {
    flatten_with_refurl(game_dir, path, 8)
}

fn flatten_with_refurl(game_dir: &Path, path: &Path, depth: u32) -> Vec<(String, String)> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let child = flatten(&text);
    if depth == 0 {
        return child;
    }
    let Some(refurl) = file_refurl(&text) else {
        return child;
    };
    let parent_path = resolve_game_path(game_dir, &refurl);
    if parent_path == path {
        return child;
    }
    let mut merged = flatten_with_refurl(game_dir, &parent_path, depth - 1);
    // Ключи ребёнка перекрывают родителя (по полному пути).
    let child_keys: std::collections::HashSet<&str> =
        child.iter().map(|(k, _)| k.as_str()).collect();
    merged.retain(|(k, _)| !child_keys.contains(k.as_str()));
    merged.extend(child);
    merged
}

/// Файловое наследование первой строки: `{refurl=<путь>}` (в самом начале
/// файла, до любого `section.begin`).
pub fn file_refurl(text: &str) -> Option<String> {
    for raw in text.lines() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix('{') {
            let inner = rest.trim_end_matches('}');
            for part in inner.split(';') {
                let part = part.trim();
                if let Some(v) = part.strip_prefix("refurl=") {
                    return Some(v.trim().to_string());
                }
            }
        }
        // Первая содержательная строка — не brace-inheritance: выходим.
        return None;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // Форма bavaca.actor (спека §2, строки 104): LOD0 — заглушка `*b.osm`,
    // LOD1 — настоящий меш через refkey; плюс стадии стройки Items[*].
    const BAVACA: &str = r"section.begin {refurl=.\data\actors\ref\refbuilding.actor}
   ActorList.Items[0].Name = bavaca.mesh
   ActorList.Items[0].LODList.Items[0].MeshObjects.LoadFromFile = .\data\actors\buildings\bav\bavacab.osm
   //ActorList.Items[0].LODList.Items[0].DistanceMax = 0
   ActorList.Items[0].LODList.Items[1] : struct.begin {refurl=.\data\actors\ref\refbuilding.actor; refkey=.ActorList.Items[0].LODList.Items[0]}
      MeshObjects.LoadFromFile = .\data\actors\buildings\bav\bavaca.osm
   struct.end
   ActorList.Items[*] : struct.begin {refurl=.\data\actors\ref\refbuilding.actor; refkey=.ActorList.Items[0]}
      Name = bavaca1.mesh
      LODList.Items[0].MeshObjects.LoadFromFile = .\data\actors\buildings\bav\bavaca1.osm
   struct.end
   ActorList.Items[*] : struct.begin {refurl=.\data\actors\ref\refbuilding.actor; refkey=.ActorList.Items[0]}
      Name = bavaca_death1.mesh
      LODList.Items[0].MeshObjects.LoadFromFile = .\data\actors\buildings\bav\bavaca_death1.osm
   struct.end
section.end
";

    #[test]
    fn flatten_resolves_indices_and_comments() {
        let flat = flatten(BAVACA);
        // Комментарий с DistanceMax не должен дать ключ со значением.
        assert!(flat
            .iter()
            .all(|(k, _)| !k.contains("distancemax") || k.starts_with("//")));
        // Items[*] после явного [0] получают индексы 1 и 2.
        assert_eq!(get(&flat, "actorlist.items[1].name"), Some("bavaca1.mesh"));
        assert_eq!(
            get(&flat, "actorlist.items[2].name"),
            Some("bavaca_death1.mesh")
        );
    }

    #[test]
    fn actor_items_parses_variants_and_lods() {
        let items = actor_items(&flatten(BAVACA));
        assert_eq!(items.len(), 3);
        let finished = &items[0];
        assert_eq!(finished.name, "bavaca.mesh");
        assert_eq!(finished.lods.len(), 2);
        // Обе LOD без явного DistanceMax → умолчание 150.
        assert!(finished.lods.iter().all(|l| l.dist_max == 150.0));
        // Стадия 1 и руины — отдельные варианты.
        assert_eq!(items[1].name, "bavaca1.mesh");
        assert_eq!(items[2].name, "bavaca_death1.mesh");
    }

    #[test]
    fn best_lod_without_files_takes_higher_index() {
        // Без папки игры num_tris недоступен → tie ломается индексом: LOD1.
        let items = actor_items(&flatten(BAVACA));
        let lod = best_lod(Path::new("/nonexistent"), &items[0]).unwrap();
        assert_eq!(lod.index, 1);
        assert!(lod.mesh_rel.ends_with("bavaca.osm"));
    }

    #[test]
    fn eurswa_gate_picks_real_by_distance() {
        // LOD0 collision DistanceMax=0, LOD1 меш DistanceMax=150.
        let text = r"section.begin {refurl=.\data\actors\ref\refbuilding.actor}
   ActorList.Items[0].Name = eurswa_gate.mesh
   ActorList.Items[0].LODList.Items[0].MeshObjects.LoadFromFile = .\a\eurswa_gatecollision.osm
   ActorList.Items[0].LODList.Items[0].DistanceMax = 0
   ActorList.Items[0].LODList.Items[1].MeshObjects.LoadFromFile = .\a\eurswa_gate.osm
   ActorList.Items[0].LODList.Items[1].DistanceMax = 150
section.end
";
        let mesh =
            select_mesh(Path::new("/none"), &flatten(text), Some("eurswa_gate.mesh")).unwrap();
        assert!(mesh.to_string_lossy().ends_with("eurswa_gate.osm"));
    }

    #[test]
    fn mortar_nested_items() {
        // Форма `ActorList.Items : struct.begin` + вложенные `[N] : struct.begin`.
        let text = r"section.begin {refurl=.\data\actors\ref\refunit.actor}
   ActorList.Items : struct.begin
      [0] : struct.begin
         Name = mortar.mesh
         LODList.Items[0].MeshObjects.LoadFromFile = .\a\mortar.oss
      struct.end
      [1] : struct.begin {refkey=.ActorList.Items[0]}
         Name = mortar_wheel_left.mesh
         LODList.Items[0].MeshObjects.LoadFromFile = .\a\mortar_wheel_left.oss
      struct.end
   struct.end
section.end
";
        let items = actor_items(&flatten(text));
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "mortar.mesh");
        assert_eq!(items[1].name, "mortar_wheel_left.mesh");
        let wheel = select_named_mesh(Path::new("/none"), &flatten(text), "mortar_wheel_left.mesh")
            .unwrap();
        assert!(wheel.to_string_lossy().ends_with("mortar_wheel_left.oss"));
    }

    #[test]
    fn child_decls_reiter_and_mortar() {
        let reiter = r"autochildrenproperty : section.begin {refurl=.\data\objects\ref\refunit.prop; refkey=autochildrenproperty}
   Enabled = True
   Mesh[0] : struct.begin
      Children : struct.begin
         [0] : struct.begin
            BaseName = reiter_horse
            DefaultMeshName = reiter_horse.mesh
            DefaultMaterialName = horseblack
         struct.end
      struct.end
   struct.end
section.end
";
        let decls = child_decls(&flatten(reiter));
        assert_eq!(
            decls,
            vec![ChildDecl {
                base_name: "reiter_horse".into(),
                material: "horseblack".into(),
                meshes: Vec::new(),
            }]
        );

        let mortar = r"autochildrenproperty : section.begin
   Mesh[0] : struct.begin
      Children : struct.begin
         [0] : struct.begin
            BaseName = mortar_wheel_left
            DefaultMaterialName = mortar
         struct.end
         [1] : struct.begin {refkey=autochildrenproperty.Mesh[0].Children[0]}
            BaseName = mortar_wheel_right
            DefaultMaterialName = mortar
         struct.end
      struct.end
   struct.end
section.end
";
        let decls = child_decls(&flatten(mortar));
        assert_eq!(decls.len(), 2);
        assert_eq!(decls[0].base_name, "mortar_wheel_left");
        assert_eq!(decls[1].base_name, "mortar_wheel_right");
    }

    /// Инструмент крестьянина — ребёнок со СПИСКОМ мешей (`peaaus.prop:29-38`):
    /// варианты читаются в порядке файла, и их номер и есть `ActorIndex`
    /// оригинала (`gc_actor_peasant_hammer = 3`, dmscript.global:931).
    #[test]
    fn child_decls_reads_peasant_tool_variants() {
        let pea = r"autochildrenproperty : section.begin
   Mesh[0] : struct.begin
      Children : struct.begin
         [0] : struct.begin
            BaseName = peaaus_tools
            DefaultMeshName = peaaus_axe.mesh
            Mesh : struct.begin
               [0] = peaaus_axe.mesh
               [1] = peaaus_bag.mesh
               [2] = peaaus_cart.mesh
               [3] = peaaus_hammer.mesh
               [4] = peaaus_hoe.mesh
               [5] = peaaus_lumber.mesh
               [6] = peaaus_pick.mesh
            struct.end
            DefaultMaterialName = peaaustools
         struct.end
      struct.end
   struct.end
section.end
";
        let decls = child_decls(&flatten(pea));
        assert_eq!(decls.len(), 1);
        assert_eq!(decls[0].base_name, "peaaus_tools");
        assert_eq!(decls[0].meshes.len(), 7);
        assert_eq!(
            decls[0].meshes[3], "peaaus_hammer.mesh",
            "молоток — индекс 3"
        );
        assert_eq!(decls[0].meshes[6], "peaaus_pick.mesh");
    }

    #[test]
    fn pikeman_has_no_children() {
        let flat = flatten("mainproperty : section.begin\n   BaseName = pikeman\nsection.end\n");
        assert!(child_decls(&flat).is_empty());
    }

    #[test]
    fn empty_template_child_is_skipped() {
        // Шаблон refunit.prop: Children[0].BaseName пуст — это не ребёнок.
        let flat = flatten(
            "autochildrenproperty : section.begin\n   Mesh[0] : struct.begin\n      Children : struct.begin\n         [0] : struct.begin\n            BaseName = \n            DefaultMaterialName = \n         struct.end\n      struct.end\n   struct.end\nsection.end\n",
        );
        assert!(child_decls(&flat).is_empty());
    }

    #[test]
    fn file_refurl_reads_first_line() {
        assert_eq!(
            file_refurl("{refurl=.\\data\\objects\\buildings\\turaca.prop}\n\nmainproperty : section.begin\n"),
            Some(".\\data\\objects\\buildings\\turaca.prop".into())
        );
        assert_eq!(file_refurl("mainproperty : section.begin\n"), None);
    }
}
