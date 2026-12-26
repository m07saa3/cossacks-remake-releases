//! Наземные декали зданий: `data/game/var/objcustom.cfg` + `data/terrain/decals`.
//!
//! Декаль — вытоптанное пятно под постройкой (у шахты и мельницы его видно на
//! любом кадре оригинала). Имя декали выводится из объекта:
//! `basename + 'd'` (`building.inc/initial.inc:120-126`), параметры лежат в
//! `objcustom.cfg` (`Decal : struct.begin` внутри записи sid), имя материала
//! по сезону — в `data/terrain/decals/decals.lib`, текстура — в `decals.mat`.
//!
//! Размер квада считает `_unit_AddDecoration` (`lib/unit.script:7058-7089`):
//!
//! ```text
//! w = h = scale · goScale        // scale из objcustom, goScale = DefaultScale
//! texscalefix = 1.3
//! w := w · texscalefix           // квад раздут в 1.3 раза,
//! texOff = −(texscalefix−1)/2    // а текстура сдвинута на −0.15 и растянута
//! ```
//!
//! То есть содержимое картинки занимает центральные `scale · DefaultScale`
//! тайла, а сам квад — в 1.3 раза больше (поля картинки прозрачные).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::text;

/// Множитель `texscalefix` (`lib/unit.script:7076`).
pub const TEX_SCALE_FIX: f32 = 1.3;

/// Декаль объекта: параметры из `objcustom.cfg` + путь к текстуре.
#[derive(Debug, Clone, PartialEq)]
pub struct DecalDef {
    /// Ключ декали. Например, `algacad` использует материалы `turacad` и `turacadw`.
    pub name: String,
    /// `Decal.scale` записи объекта (у шахт 11, у мельницы своё).
    pub scale: f32,
    /// Смещение пятна относительно центра здания, тайлы (у шахт 0).
    pub offx: f32,
    pub offy: f32,
    /// Доворот пятна относительно разворота здания, градусы (у шахт 0).
    pub angle: f32,
    /// Диффузка (`data/terrain/decals/buildings/*.dds`).
    pub texture: Option<PathBuf>,
}

impl DecalDef {
    /// Сторона квада в тайлах: `scale · DefaultScale · 1.3`.
    pub fn quad_size(&self, object_scale: f32) -> f32 {
        self.scale * object_scale * TEX_SCALE_FIX
    }
}

/// Декаль здания `sid` (None — у объекта её нет либо нет копии игры).
pub fn load_decal(game_dir: &Path, sid: &str) -> Option<DecalDef> {
    load_seasonal_decal(game_dir, sid, false)
}

/// Декаль здания с привязкой к материалу сезона. Геометрия и ключ общие.
pub fn load_seasonal_decal(game_dir: &Path, sid: &str, winter: bool) -> Option<DecalDef> {
    let name = format!("{sid}d");
    let cfg = game_dir
        .join("data")
        .join("game")
        .join("var")
        .join("objcustom.cfg");
    let raw = fs::read_to_string(cfg).ok()?;
    let (scale, offx, offy, angle) = decal_params(&raw, sid)?;
    Some(DecalDef {
        texture: seasonal_decal_texture(game_dir, &name, winter),
        name,
        scale,
        offx,
        offy,
        angle,
    })
}

/// Блок `Decal` записи `sid = …` в тексте `objcustom.cfg` (чистая функция).
pub fn decal_params(raw: &str, sid: &str) -> Option<(f32, f32, f32, f32)> {
    let mut cur: Option<&str> = None;
    let mut inside = false;
    let (mut scale, mut offx, mut offy, mut angle) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for line in raw.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("sid = ") {
            cur = Some(v.trim());
            continue;
        }
        if line == "Decal : struct.begin" {
            inside = cur == Some(sid);
            continue;
        }
        if !inside {
            continue;
        }
        if line == "struct.end" {
            return (scale > 0.0).then_some((scale, offx, offy, angle));
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let Ok(v) = value.trim().parse::<f32>() else {
            continue;
        };
        match key.trim() {
            "scale" => scale = v,
            "offx" => offx = v,
            "offy" => offy = v,
            "angle" => angle = v,
            _ => {}
        }
    }
    None
}

/// Текстура декали по имени материала из `data/terrain/decals/decals.mat`.
/// Отдельный поиск: этот `.mat` лежит вне `data/materials`, куда смотрит
/// [`crate::text::find_material`].
pub fn decal_texture(game_dir: &Path, name: &str) -> Option<PathBuf> {
    library(game_dir).textures.get(name).cloned()
}

/// Поиск по ключу декали, в том числе поля (`decals.lib:38–41`).
/// Без записи в библиотеке сохраняется прямой поиск по имени материала.
pub fn seasonal_decal_texture(game_dir: &Path, name: &str, winter: bool) -> Option<PathBuf> {
    let lib = library(game_dir);
    let material =
        lib.decals.get(name).map_or(
            name,
            |pair| {
                if winter {
                    &pair.winter
                } else {
                    &pair.summer
                }
            },
        );
    lib.textures.get(material).cloned()
}

struct Materials {
    summer: String,
    winter: String,
}

// decals.lib:1–9,37–44,89–94,1297–1305. Полные и ссылочные записи используют
// тот же синтаксис секций, что и .mat. Каждая сезонная строка независимо
// заменяет базовое имя, если непуста (cossacks.exe:0x0080b27c).
fn decal_entries(raw: &str) -> impl Iterator<Item = (String, Materials)> {
    text::parse_mat_sections(raw).into_iter().filter_map(|s| {
        let name = s.get("name")?;
        let base = s.get("decal.material.libmaterialname").unwrap_or(name);
        let summer = s.get("decal.summerlibmaterialname").unwrap_or(base);
        let winter = s.get("decal.winterlibmaterialname").unwrap_or(base);
        Some((
            name.into(),
            Materials {
                summer: summer.into(),
                winter: winter.into(),
            },
        ))
    })
}

struct Library {
    decals: BTreeMap<String, Materials>,
    textures: BTreeMap<String, PathBuf>,
}

// Кэш на каталог установки, сразу для обоих сезонов. При смене карты
// выбор пары производится заново, но библиотека повторно не читается.
fn library(game_dir: &Path) -> Arc<Library> {
    static CACHE: Mutex<BTreeMap<PathBuf, Arc<Library>>> = Mutex::new(BTreeMap::new());
    let mut cache = CACHE.lock().unwrap();
    if let Some(lib) = cache.get(game_dir) {
        return Arc::clone(lib);
    }
    let dir = game_dir.join("data/terrain/decals");
    let raw = fs::read_to_string(dir.join("decals.lib")).unwrap_or_default();
    let decals = decal_entries(&raw).collect();
    let textures = text::parse_mat_file(game_dir, &dir.join("decals.mat"))
        .into_iter()
        .filter_map(|(key, material)| Some((key, material.texture?)))
        .collect();
    let lib = Arc::new(Library { decals, textures });
    cache.insert(game_dir.to_owned(), Arc::clone(&lib));
    lib
}

#[cfg(test)]
mod season_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Точная форма записи `objcustom.cfg:10524-10564` (золотая шахта).
    const CFG: &str = "\
   [*] : struct.begin
      sid = eurcoa
      Decal : struct.begin
         scale = 9
         offx = 0
         offy = 0
         angle = 0
      struct.end
   struct.end
   [*] : struct.begin
      sid = eurgol
      ExitPoints : struct.begin
         [*] : struct.begin
            x = 0.27
         struct.end
      struct.end
      Decal : struct.begin
         scale = 11
         offx = 0
         offy = 0
         angle = 0
      struct.end
   struct.end
";

    #[test]
    fn decal_params_pick_right_entry() {
        assert_eq!(decal_params(CFG, "eurgol"), Some((11.0, 0.0, 0.0, 0.0)));
        assert_eq!(decal_params(CFG, "eurcoa"), Some((9.0, 0.0, 0.0, 0.0)));
        assert_eq!(decal_params(CFG, "aushou"), None);
    }

    /// Квад декали золотой шахты: `11 · 0.51 · 1.3 = 7.293` тайла
    /// (`docs/spec/nature-deposits.md` §4.3).
    #[test]
    fn quad_size_matches_spec() {
        let d = DecalDef {
            name: "eurgold".into(),
            scale: 11.0,
            offx: 0.0,
            offy: 0.0,
            angle: 0.0,
            texture: None,
        };
        assert!((d.quad_size(0.51) - 7.293).abs() < 1e-3);
    }

    /// Реальные файлы игры: у трёх шахт `scale = 11` и текстура на месте.
    #[test]
    fn real_mine_decals() {
        let Ok(dir) = crate::find_game_dir(None) else {
            return;
        };
        for sid in ["eurgol", "euriro", "eurcoa"] {
            let d = load_decal(&dir, sid).unwrap_or_else(|| panic!("нет декали {sid}"));
            assert_eq!(d.scale, 11.0, "{sid}");
            assert_eq!(d.name, format!("{sid}d"));
            assert!(
                d.texture.as_ref().is_some_and(|p| p.is_file()),
                "{sid}: текстура декали не найдена"
            );
        }
        // У мельницы декаль тоже есть (её видно на `obs.18.building.png`).
        assert!(load_decal(&dir, "eurmil").is_some_and(|d| d.scale > 0.0));
    }
}
