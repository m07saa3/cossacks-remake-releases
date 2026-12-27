//! Сезон КАРТЫ на стороне клиента: зимние тайлы земли, зимние диффузки
//! объектов и зимний тон тени.
//!
//! # Что зима на самом деле меняет
//!
//! Ядро о зиме знает ровно одно — лиственные деревья на зимней карте не
//! рождаются (`sim::season::apply_winter`, кирпич N-K43). Всё остальное,
//! что видно на зимнем кадре, — вид, и живёт оно здесь:
//!
//! 1. **Тайлы земли.** Имя блока тайлов оригинал берёт из НАБОРА СЕЗОНА
//!    (`data/terrain/tiles/terrain.presets`): зимний набор — зеркало летнего,
//!    124 записи против 124, блок с тем же порядковым номером зовётся
//!    `<имя>_winter` (`terrain.presets:2-131` против `:133-262`). Ровно то же
//!    правило скрипт применяет и руками там, где имя блока написано в тексте:
//!    `if GetSeasonType=2 then newtile := newtile+'_winter'`
//!    (`common.inc/texturemap.inc:525-526, 605-606, 639-640`). Отсюда
//!    [`winter_block`] — один суффикс на оба пути.
//!
//!    Совпадают в двух наборах ровно три имени: `alpha0a` (86), `alpha0b`
//!    (110), `alpha0c` (123) — зимних двойников у них нет. Их-то и
//!    переставляет отдельным проходом `_misc_SetSeason`
//!    (`lib/miscext.script:1609-1627`, `alpha0a` -> `alpha0b`). На
//!    СГЕНЕРИРОВАННОЙ карте этот проход ничего не делает: базовый узор
//!    (`data/gen/bitmap/ext/tile_lowground.bmp`, `tile_highground.bmp`)
//!    пользуется индексами 0, 1, 6…9 и 77…85, индексов 86/110/123 в обеих
//!    картинках НОЛЬ (замер N-C43). Поэтому его здесь нет.
//!
//! 2. **Диффузки объектов.** `UseSeasonMaterial = True` в `.prop` включает
//!    вторую пару списков материалов: `UseableSummerMaterials` и
//!    `UseableWinterMaterials` (`objects/env/pine.prop:33-43`). Зима — не
//!    «дописать `w`», а взять из зимнего списка запись с ТЕМ ЖЕ номером:
//!    из 1285 просмотренных `.prop` игры 911 несут `UseSeasonMaterial = True`
//!    вместе с сезонными списками. Для вложенных списков это 65 летних имён,
//!    для плоских записей корпусов зданий ещё 236. Две пары себе же и равны
//!    (`red`, `yellow`). Отсюда [`winter_texture`]: таблица строится из
//!    самих `.prop`, а сопоставляется по ДИФФУЗКЕ — имя разыгранного
//!    материала наружу импортёр не отдаёт, отдаёт картинку.
//!
//! 3. **Тон тени.** `GetSeasonType = 2` -> `SetCurrentColorTableIndex(6)`
//!    (`common.inc/onloadfull.inc:70-72`, `common.inc/dogenerate.inc:2075-2077`),
//!    а таблица 6 палитры — `ShadowBlendingDiffuse = 180,180,200,128`
//!    (`data/env/colors/colors.lib:95-96`) против летних `140,140,140`
//!    (`:33`). См. [`shadow_tint`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Суффикс зимнего блока тайлов (`texturemap.inc:526`).
pub const WINTER_TILE_SUFFIX: &str = "_winter";

/// Три блока, у которых зимнего двойника в наборе НЕТ: в обоих наборах
/// `terrain.presets` они стоят под одним именем (номера 86, 110, 123).
const NO_WINTER_BLOCK: [&str; 3] = ["alpha0a", "alpha0b", "alpha0c"];

/// Имя блока тайлов зимой. `alpha0a/b/c` возвращаются как есть — зимнего
/// двойника у них нет (см. шапку модуля).
pub fn winter_block(block: &str) -> String {
    if NO_WINTER_BLOCK
        .iter()
        .any(|b| b.eq_ignore_ascii_case(block))
    {
        return block.to_string();
    }
    format!("{block}{WINTER_TILE_SUFFIX}")
}

/// `140,140,140` (`colors.lib:33`) — статическая таблица 0, лето.
pub const SHADOW_TINT_SUMMER: [f32; 3] = [140.0 / 255.0, 140.0 / 255.0, 140.0 / 255.0];
/// `180,180,200` (`colors.lib:96`) — статическая таблица 6, зима.
pub const SHADOW_TINT_WINTER: [f32; 3] = [180.0 / 255.0, 180.0 / 255.0, 200.0 / 255.0];

/// Тон тени сезона — `ShadowBlendingDiffuse` статической таблицы палитры,
/// 0…1 на канал. Выбор таблицы: `if GetSeasonType=2 then
/// SetCurrentColorTableIndex(6)` (`onloadfull.inc:70-72`,
/// `dogenerate.inc:2075-2077`).
pub fn shadow_tint(winter: bool) -> [f32; 3] {
    if winter {
        SHADOW_TINT_WINTER
    } else {
        SHADOW_TINT_SUMMER
    }
}

// ---------------------------------------------------------------------------
// Зимние диффузки объектов (`UseSeasonMaterial`)
// ---------------------------------------------------------------------------

/// Зимняя диффузка вместо летней; `None` — у этой картинки зимнего двойника
/// нет (материал не сезонный, зимняя запись равна летней либо зимнего
/// материала в игре нет вовсе — например, `decortree1w`, `frigatew`).
///
/// Ключ — путь картинки, а не имя материала: наружу импортёр отдаёт из
/// разыгранного материала только `texture_path` (`importer::load_env`,
/// `importer::load_building_child`), и подменять картинку на картинку —
/// единственный способ не переигрывать розыгрыш заново.
pub fn winter_texture(game_dir: &Path, texture: &Path) -> Option<PathBuf> {
    texture_map(game_dir).get(texture).cloned()
}

/// Диффузка блока тайлов: имя блока -> `Material.Texture.image` из
/// `data/terrain/tiles/tiles.mat`.
///
/// Летом имя файла совпадает с именем блока (`grass1` -> `grass1.dds`), и до
/// зимы этого хватало. Зимой не совпадает НИ РАЗУ: `grass1_winter` лежит в
/// `winter10.dds`, `grass2_winter` — в `winter9.dds` (`tiles.mat:454-459`),
/// 36 разных картинок на 124 блока (23 `winter*.dds`, 12 `desert*.dds` и
/// `grass1.dds`, доставшийся трём `alpha0*`). Поэтому имя разрешается через
/// `.mat`, как это
/// делает и сам движок (`MapGetTileIndexByTileBlock`).
pub fn tile_texture(game_dir: &Path, block: &str) -> Option<PathBuf> {
    tiles_mat(game_dir)
        .get(&block.to_ascii_lowercase())
        .cloned()
}

/// Таблица «летняя картинка -> зимняя картинка», собранная один раз на папку
/// игры.
fn texture_map(game_dir: &Path) -> Arc<BTreeMap<PathBuf, PathBuf>> {
    cached(&SEASON_TEXTURES, game_dir, |dir| {
        let mut out = BTreeMap::new();
        for (summer, winter) in season_material_pairs(dir) {
            if summer == winter {
                continue; // `red`, `yellow` — зимняя запись равна летней
            }
            let (Some(s), Some(w)) = (
                importer::text::find_material_texture(dir, &summer),
                importer::text::find_material_texture(dir, &winter),
            ) else {
                // Без пары записей .mat остаётся летний материал.
                // Например, `decortree1w` и `frigatew` (долг 4 в N-C43).
                continue;
            };
            if s != w {
                out.insert(s, w);
            }
        }
        out
    })
}

/// Имена блоков тайлов -> путь диффузки (`tiles.mat`), имя в нижнем регистре.
fn tiles_mat(game_dir: &Path) -> Arc<BTreeMap<String, PathBuf>> {
    cached(&TILE_TEXTURES, game_dir, |dir| {
        let path = dir
            .join("data")
            .join("terrain")
            .join("tiles")
            .join("tiles.mat");
        importer::text::parse_mat_file(dir, &path)
            .into_iter()
            .filter_map(|(name, info)| Some((name.to_ascii_lowercase(), info.texture?)))
            .collect()
    })
}

/// Пары `UseableSummerMaterials[i]` -> `UseableWinterMaterials[i]` из всех
/// `.prop` игры, в нижнем регистре.
///
/// У вложенных списков (например, `env/pine.prop:33–43`) все 24 файла
/// с выключенным флагом обходятся без сезонных записей. Для плоских
/// ключей корпусов проверяем флаг конкретного меша.
fn season_material_pairs(game_dir: &Path) -> Vec<(String, String)> {
    let mut props = Vec::new();
    let objects = game_dir.join("data").join("objects");
    let buildings = objects.join("buildings");
    importer::text::collect_files(&objects, "prop", &mut props);
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    for path in props {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let pairs = if path.parent() == Some(buildings.as_path()) {
            building_season_pairs(&text)
        } else {
            parse_season_pairs(&text)
        };
        for (s, w) in pairs {
            out.entry(s).or_insert(w);
        }
    }
    out.into_iter().collect()
}

/// `objects/buildings/spacen.prop:16–18`. Развёрнутый ключ сохраняет
/// и номер меша, и индекс материала. У довесков из `attach` материал
/// назначается по стадии (`importer::BuildStage::child_material`).
fn building_season_pairs(text: &str) -> Vec<(String, String)> {
    let flat = importer::actor::flatten(text);
    let values: BTreeMap<_, _> = flat.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    flat.iter()
        .filter_map(|(key, summer)| {
            let (mesh, index) = key.split_once(".useablesummermaterials[")?;
            if !mesh.starts_with("materialproperty.mesh[") {
                return None;
            }
            let enabled = values.get(format!("{mesh}.useseasonmaterial").as_str())?;
            if !enabled.eq_ignore_ascii_case("true") {
                return None;
            }
            let winter = values.get(format!("{mesh}.useablewintermaterials[{index}").as_str())?;
            Some((summer.to_ascii_lowercase(), winter.to_ascii_lowercase()))
        })
        .collect()
}

/// Пары сезонных материалов ОДНОГО `.prop`. Разбор текстом, чтобы тест не
/// зависел от копии игры.
///
/// Плоский `parse_kv` тут не годится: записи обоих списков зовутся одинаково
/// (`[i] = имя`) и различаются только тем, в каком `struct.begin` лежат.
pub fn parse_season_pairs(text: &str) -> Vec<(String, String)> {
    let mut summer: Vec<(usize, String)> = Vec::new();
    let mut winter: Vec<(usize, String)> = Vec::new();
    let mut out = Vec::new();
    // В каком из двух списков идёт разбор: 1 — летний, 2 — зимний, 0 — вне.
    let mut list = 0u8;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("UseableSummerMaterials") {
            // Слот меша начинается с летнего списка — предыдущую пару
            // списков сводим здесь, чтобы номера слотов не смешались.
            flush_pairs(&mut summer, &mut winter, &mut out);
            list = 1;
            continue;
        }
        if t.starts_with("UseableWinterMaterials") {
            list = 2;
            continue;
        }
        if t.starts_with("UseableMaterials") {
            list = 0;
            continue;
        }
        if t == "struct.end" {
            list = 0;
            continue;
        }
        if list == 0 {
            continue;
        }
        let Some((idx, name)) = list_entry(t) else {
            continue;
        };
        if list == 1 {
            summer.push((idx, name));
        } else {
            winter.push((idx, name));
        }
    }
    flush_pairs(&mut summer, &mut winter, &mut out);
    out
}

/// Свести накопленную пару списков ОДНОГО слота меша по номеру записи.
fn flush_pairs(
    summer: &mut Vec<(usize, String)>,
    winter: &mut Vec<(usize, String)>,
    out: &mut Vec<(String, String)>,
) {
    for (i, s) in summer.iter() {
        if let Some((_, w)) = winter.iter().find(|(j, _)| j == i) {
            out.push((s.clone(), w.clone()));
        }
    }
    summer.clear();
    winter.clear();
}

/// Запись списка `[i] = значение`.
fn list_entry(line: &str) -> Option<(usize, String)> {
    let rest = line.strip_prefix('[')?;
    let (idx, rest) = rest.split_once(']')?;
    let value = rest.trim_start().strip_prefix('=')?.trim();
    Some((idx.trim().parse().ok()?, value.to_ascii_lowercase()))
}

type Cache<V> = Mutex<Option<Vec<(PathBuf, Arc<V>)>>>;

static SEASON_TEXTURES: Cache<BTreeMap<PathBuf, PathBuf>> = Mutex::new(None);
static TILE_TEXTURES: Cache<BTreeMap<String, PathBuf>> = Mutex::new(None);

/// Справочник на папку игры: считается один раз на процесс. Тот же довод,
/// что у `importer::text::material_index`, — папка игры у нас только на
/// чтение и во время работы не меняется. Обход тут на 1285 `.prop`, и
/// зовётся он только на зимней карте.
fn cached<V>(cache: &Cache<V>, game_dir: &Path, build: impl FnOnce(&Path) -> V) -> Arc<V> {
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    let list = guard.get_or_insert_with(Vec::new);
    if let Some((_, v)) = list.iter().find(|(d, _)| d == game_dir) {
        return v.clone();
    }
    let v = Arc::new(build(game_dir));
    list.push((game_dir.to_path_buf(), v.clone()));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Кусок `pine.prop:20-43` — оба списка одного слота меша.
    const PINE: &str = "\
      [0] : struct.begin
         DefaultMaterialName = pine1
         RandomMaterialName = True
         UseableMaterials : struct.begin
            [0] = pine1
            [1] = pine2
            [2] = pine3
         struct.end
         UseSeasonMaterial = True
         UseableSummerMaterials : struct.begin
            [0] = pine1
            [1] = pine2
            [2] = pine3
         struct.end
         UseableWinterMaterials : struct.begin
            [0] = pine1w
            [1] = pine2w
            [2] = pine3w
         struct.end
      struct.end";

    #[test]
    fn building_season_pairs_match_mesh_and_material_slot_only_when_enabled() {
        let text = "
            materialproperty : section.begin
                Mesh[0].UseSeasonMaterial = True
                Mesh[0].UseableSummerMaterials[0] = first
                Mesh[0].UseableSummerMaterials[1] = second
                Mesh[0].UseableWinterMaterials[1] = snow
                Mesh[1].UseSeasonMaterial = False
                Mesh[1].UseableSummerMaterials[0] = disabled
                Mesh[1].UseableWinterMaterials[0] = unused
            section.end";
        assert_eq!(
            building_season_pairs(text),
            vec![("second".to_string(), "snow".to_string())]
        );
    }

    /// Пары берутся из СЕЗОННЫХ списков и по номеру записи; `UseableMaterials`
    /// (тот же набор имён, но без зимы) в таблицу не попадает.
    #[test]
    fn season_pairs_come_from_the_two_seasonal_lists() {
        let p = parse_season_pairs(PINE);
        assert_eq!(
            p,
            vec![
                ("pine1".to_string(), "pine1w".to_string()),
                ("pine2".to_string(), "pine2w".to_string()),
                ("pine3".to_string(), "pine3w".to_string()),
            ]
        );
    }

    /// Два слота меша подряд не смешиваются: пары сводятся по слоту.
    #[test]
    fn season_pairs_do_not_leak_between_mesh_slots() {
        let two = format!("{PINE}\n{}", PINE.replace("pine", "burch"));
        let p = parse_season_pairs(&two);
        assert_eq!(p.len(), 6);
        assert!(p.contains(&("burch2".to_string(), "burch2w".to_string())));
        assert!(
            !p.iter()
                .any(|(s, w)| s.starts_with("pine") && w.starts_with("burch")),
            "{p:?}"
        );
    }

    /// Зимний блок тайлов — суффикс `_winter` (`texturemap.inc:526`), кроме
    /// трёх имён, у которых зимнего двойника в наборе нет.
    #[test]
    fn winter_block_adds_the_suffix_except_the_three_alphas() {
        assert_eq!(winter_block("grass1"), "grass1_winter");
        assert_eq!(winter_block("sandsea5"), "sandsea5_winter");
        assert_eq!(winter_block("rock4"), "rock4_winter");
        assert_eq!(winter_block("test8"), "test8_winter");
        for b in NO_WINTER_BLOCK {
            assert_eq!(winter_block(b), b, "у {b} зимнего двойника нет");
        }
    }

    /// Тон тени — байты палитры, а не «примерно синее».
    #[test]
    fn shadow_tint_is_the_palette_bytes() {
        let s = shadow_tint(false);
        let w = shadow_tint(true);
        assert!((s[0] - 0.549_019_6).abs() < 1e-6, "{s:?}");
        assert!((w[0] - 0.705_882_4).abs() < 1e-6, "{w:?}");
        assert_eq!(w[0], w[1], "зимой красный и зелёный равны");
        assert!((w[2] - 0.784_313_7).abs() < 1e-6, "{w:?}");
        assert!(w[2] > w[0], "зимняя тень синее летней");
        assert!(w[0] > s[0], "зимняя тень светлее летней");
    }

    /// На копии игры: таблица однозначна (одно летнее имя — одно зимнее) и
    /// содержит те самые имена, которые называет спека
    /// (`revision-props-vs-importer.md` §5): `pine1w`, `landstonew`,
    /// `burch1w..3w`, `field1w..4w`, `detailw`.
    #[test]
    fn season_pairs_of_the_game_are_unambiguous() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let pairs = season_material_pairs(&dir);
        let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
        for (s, w) in &pairs {
            if let Some(prev) = seen.insert(s, w) {
                assert_eq!(prev, w.as_str(), "у {s} два разных зимних двойника");
            }
        }
        assert!(pairs.len() >= 60, "пар в игре {}", pairs.len());
        for want in [
            ("pine1", "pine1w"),
            ("pine2", "pine2w"),
            ("pine3", "pine3w"),
            ("landstone", "landstonew"),
            ("burch1", "burch1w"),
            ("burch2", "burch2w"),
            ("burch3", "burch3w"),
            ("field1", "field1w"),
            ("field4", "field4w"),
            ("detail", "detailw"),
            ("spacen", "spacenw"),
            ("engcen", "engcenw"),
            ("spahou", "spahouw"),
            ("rocks", "rocksw"),
            ("grassforest", "grassforestw"),
        ] {
            assert!(
                pairs.contains(&(want.0.to_string(), want.1.to_string())),
                "пары {want:?} в игре нет"
            );
        }
        // `red` объявлен сезонным, но зимняя запись равна летней — в таблицу
        // КАРТИНОК он попасть не должен (проверяет соседний тест).
        assert!(pairs.contains(&("red".to_string(), "red".to_string())));
    }

    /// На копии игры: подмена диффузки идёт по материалам, а не по имени
    /// файла, зимняя картинка существует, а несезонное не трогается.
    #[test]
    fn winter_texture_swaps_the_seasonal_diffuse_only() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let pine = importer::text::find_material_texture(&dir, "pine1").expect("материал pine1");
        let pinew = winter_texture(&dir, &pine).expect("зимняя сосна");
        assert!(pinew.ends_with("pine1w.dds"), "{pinew:?}");
        assert!(pinew.is_file(), "{pinew:?} нет на диске");
        let detail = importer::text::find_material_texture(&dir, "detail").expect("detail");
        assert!(winter_texture(&dir, &detail)
            .expect("зимняя детализация")
            .ends_with("detailw.dds"));
        let red = importer::text::find_material_texture(&dir, "red").expect("red");
        assert_eq!(winter_texture(&dir, &red), None, "у `red` зима равна лету");
        // У материала без сезонной пары диффузка не подменяется.
        if let Some(body) = importer::text::find_material_texture(&dir, "eurbar") {
            assert_eq!(
                winter_texture(&dir, &body),
                None,
                "у eurbar нет сезонной пары"
            );
        }
    }

    /// На копии игры: зимний блок тайлов разрешается в СВОЮ картинку, и это
    /// не `<имя блока>.dds` (`grass1_winter` -> `winter10.dds`,
    /// `tiles.mat:454-455`).
    #[test]
    fn winter_tile_blocks_resolve_through_the_mat() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let summer = tile_texture(&dir, "grass1").expect("grass1");
        assert!(summer.ends_with("grass1.dds"), "{summer:?}");
        let winter = tile_texture(&dir, &winter_block("grass1")).expect("grass1_winter");
        assert!(winter.ends_with("winter10.dds"), "{winter:?}");
        assert!(winter.is_file(), "{winter:?} нет на диске");
        // Каждый блок, который кладёт наша земля (базовый узор + пляж +
        // камень), обязан иметь зимний двойник с существующей картинкой —
        // иначе зимняя карта осыпется обратно в летнюю траву.
        for b in [
            "grass1", "grass2", "grass7", "grass8", "grass9", "grass10", "test6", "test7", "test8",
            "test9", "test11", "test12", "test13", "test14", "sandsea1", "sandsea5", "sandsea6",
            "rock1", "rock3", "rock4", "rock7", "rock8",
        ] {
            let p = tile_texture(&dir, &winter_block(b)).unwrap_or_else(|| panic!("{b} зимой"));
            assert!(p.is_file(), "{b}: {p:?} нет на диске");
        }
    }
}
