//! Атлас интерфейса: `data\hud\hud.mat` + `data\hud\hud.tex`.
//!
//! Весь HUD оригинала (полоса ресурсов, панель выделения, производство,
//! миникарта, диалоги) собран не из отдельных картинок, а из именованных
//! прямоугольников в общих BMP-атласах. Разбор этих двух файлов — фундамент
//! под каждую панель; спека — `docs/spec/hud.md` §3.
//!
//! Формат (текст, секции движка GSC):
//!
//! ```text
//! section.begin {refurl=.\data\hud\ref\reflibmat.mat}
//!    Material.Name = resourcepanel.background
//!    Material.LibTextureName = tex03
//!    Material.TextureCoord.ImageH = 512
//!    Material.TextureCoord.CoordX = 386
//!    Material.TextureCoord.CoordY = 183
//!    Material.TextureCoord.CoordW = 1159
//!    Material.TextureCoord.CoordH = 58
//! section.end
//! ```
//!
//! Правила разбора (hud.md §3.1):
//!
//! 1. `refurl` — прототип; на нарезку влияет ровно один его ключ:
//!    `TextureCoord.ImageW = ImageH = 2048` (`ref/reflibmat.mat:14-17`),
//!    поэтому прототипы не читаются, а дефолт зашит в [`DEFAULT_IMAGE_SIZE`].
//! 2. Строки с `//` — комментарии; закомментированные секции в базу не идут.
//! 3. Материал атласный, если есть `LibTextureName` + `Coord{X,Y,W,H}`;
//!    материал-картинка — если есть `Texture.image` и нет прямоугольника.
//! 4. Нулевая секция `loaddummy` в начале файла записана в другом синтаксисе
//!    (`Material : struct.begin` / `name = ...`) — ключа `Material.Name` в ней
//!    нет, так что она отсеивается сама.
//! 5. `CoordX/CoordY` — левый верхний угол в пикселях уже развёрнутого
//!    (сверху вниз) BMP.
//! 6. `ImageW/ImageH` — размер картинки на момент авторинга. У 11 материалов
//!    он не совпадает с реальным BMP; такие помечаются
//!    [`HudRect::broken`] — рисовать их нельзя (hud.md §3.3, §8.2).

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::bmp::{self, BmpImage};
use crate::editor::cp1251_to_string;
use crate::text::resolve_game_path;

/// Дефолт прототипа `ref/reflibmat.mat:14-17` — размер картинки, для которой
/// записаны координаты, если в самой секции `ImageW`/`ImageH` не заданы.
pub const DEFAULT_IMAGE_SIZE: u32 = 2048;

/// Версия формата кэша `asset-cache/hud-atlas.bin`.
pub const HUD_CACHE_VERSION: u32 = 1;

/// Суффиксы состояний кнопки (`_gui_CreateButton`, `gui.script:388-435`):
/// движок ищет `<материал><суффикс>` и только при отсутствии `.normal`
/// рисует сам `<материал>`.
pub const BUTTON_STATES: [&str; 5] = [".normal", ".hover", ".pressed", ".disabled", ".checked"];

/// Атлас: `LibTextureName` → BMP и его настоящий размер.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HudLib {
    pub name: String,
    pub image: PathBuf,
    /// Реальный размер BMP; (0, 0) — файла нет или заголовок не прочитан.
    pub width: u32,
    pub height: u32,
}

/// Прямоугольник материала в атласе.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HudRect {
    pub lib: String,
    pub image: PathBuf,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    /// `ImageW`/`ImageH` из секции (с дефолтом [`DEFAULT_IMAGE_SIZE`]).
    pub declared: (u32, u32),
    /// Объявленный размер не совпал с реальным BMP: координаты указывают в
    /// пустоту (hud.md §3.3). Материал считается мёртвым — не рисовать.
    pub broken: bool,
}

/// Материал HUD: либо вырезка из атласа, либо самостоятельная картинка.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HudMaterial {
    Atlas(HudRect),
    /// `Material.Texture.image = <путь>` без прямоугольника
    /// (`misc.blank`, `misc.todo`, `misc.glow.1`, ...).
    File {
        image: PathBuf,
    },
}

impl HudMaterial {
    pub fn rect(&self) -> Option<&HudRect> {
        match self {
            HudMaterial::Atlas(r) => Some(r),
            HudMaterial::File { .. } => None,
        }
    }
}

/// Разобранные `hud.mat` + `hud.tex`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HudAtlas {
    /// `LibTextureName` → BMP (`hud.tex`).
    pub libs: BTreeMap<String, HudLib>,
    /// Имя материала → источник пикселей.
    pub materials: BTreeMap<String, HudMaterial>,
    /// Материалы, чей `LibTextureName` не нашёлся в `hud.tex` (диагностика;
    /// в данных игры пусто).
    pub unknown_libs: Vec<String>,
    /// Сколько раскомментированных секций с `Material.Name` было в файле
    /// (841 в данных игры). Имён меньше: восемь `old.*` объявлены дважды, и
    /// побеждает последнее объявление — как в библиотеке материалов движка.
    pub declarations: usize,
}

impl HudAtlas {
    pub fn get(&self, material: &str) -> Option<&HudMaterial> {
        self.materials.get(material)
    }

    /// Прямоугольник живого атласного материала (битые и файловые — `None`).
    pub fn rect(&self, material: &str) -> Option<&HudRect> {
        self.get(material)
            .and_then(HudMaterial::rect)
            .filter(|r| !r.broken)
    }

    /// Размер материала в пикселях (`GetGUITextureWidth/Height` оригинала).
    pub fn size(&self, material: &str) -> Option<(u32, u32)> {
        self.rect(material).map(|r| (r.w, r.h))
    }

    /// Имя материала для состояния кнопки: `<base><state>`, иначе
    /// `<base>.normal`, иначе сам `<base>` (`gui.script:388-435`).
    pub fn button_material(&self, base: &str, state: &str) -> Option<String> {
        for name in [format!("{base}{state}"), format!("{base}.normal")] {
            if self.rect(&name).is_some() {
                return Some(name);
            }
        }
        self.rect(base).map(|_| base.to_string())
    }

    /// Сколько материалов какого рода (гейт спеки §9.1).
    pub fn counts(&self) -> HudCounts {
        let mut c = HudCounts::default();
        for m in self.materials.values() {
            match m {
                HudMaterial::Atlas(r) => {
                    c.atlas += 1;
                    if r.broken {
                        c.broken += 1;
                    }
                }
                HudMaterial::File { .. } => c.file += 1,
            }
        }
        c.total = self.materials.len();
        c
    }
}

/// Разбивка базы по видам материалов.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HudCounts {
    pub total: usize,
    pub atlas: usize,
    pub file: usize,
    pub broken: usize,
}

/// Одна секция `key = value` файла GSC. Общая для `hud.mat`/`hud.tex` и
/// `brushes.mat` ([`crate::brush`]) — формат у них один.
pub(crate) fn parse_sections(text: &str) -> Vec<BTreeMap<String, String>> {
    let mut out = Vec::new();
    let mut cur: BTreeMap<String, String> = BTreeMap::new();
    let mut inside = false;
    for line in text.lines() {
        let t = line.trim();
        // Комментарии оригинала: и целые закомментированные секции, и
        // отдельные строки внутри живых секций.
        if t.starts_with("//") {
            continue;
        }
        if t.starts_with("section.begin") {
            cur.clear();
            inside = true;
        } else if t.starts_with("section.end") {
            if inside {
                out.push(std::mem::take(&mut cur));
            }
            inside = false;
        } else if let Some((k, v)) = t.split_once('=') {
            cur.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    out
}

/// `hud.tex`: `LibTextureName` → относительный путь картинки.
pub fn parse_hud_tex(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for s in parse_sections(text) {
        if let (Some(name), Some(img)) = (s.get("libtexturename"), s.get("image")) {
            if !name.is_empty() && !img.is_empty() {
                out.insert(name.clone(), img.clone());
            }
        }
    }
    out
}

/// Сырая запись `hud.mat`: имя → (lib, прямоугольник, объявленный размер)
/// либо имя → путь картинки.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawMaterial {
    Atlas {
        lib: String,
        coord: [u32; 4],
        declared: (u32, u32),
    },
    File {
        image: String,
    },
}

/// `hud.mat` без обращения к файловой системе (пригодно для тестов).
/// Второе значение — число раскомментированных секций с `Material.Name`
/// (объявлений больше, чем имён: восемь `old.*` объявлены дважды).
pub fn parse_hud_mat(text: &str) -> (BTreeMap<String, RawMaterial>, usize) {
    let mut out = BTreeMap::new();
    let mut declarations = 0usize;
    for s in parse_sections(text) {
        let Some(name) = s.get("material.name").filter(|n| !n.is_empty()) else {
            continue;
        };
        declarations += 1;
        let num = |k: &str, default: u32| -> u32 {
            s.get(k).and_then(|v| v.parse().ok()).unwrap_or(default)
        };
        let lib = s
            .get("material.libtexturename")
            .filter(|l| !l.is_empty())
            .cloned();
        let has_coord = s.contains_key("material.texturecoord.coordw");
        match (lib, has_coord) {
            (Some(lib), true) => {
                out.insert(
                    name.clone(),
                    RawMaterial::Atlas {
                        lib,
                        coord: [
                            num("material.texturecoord.coordx", 0),
                            num("material.texturecoord.coordy", 0),
                            num("material.texturecoord.coordw", 0),
                            num("material.texturecoord.coordh", 0),
                        ],
                        declared: (
                            num("material.texturecoord.imagew", DEFAULT_IMAGE_SIZE),
                            num("material.texturecoord.imageh", DEFAULT_IMAGE_SIZE),
                        ),
                    },
                );
            }
            _ => {
                if let Some(img) = s.get("material.texture.image").filter(|i| !i.is_empty()) {
                    out.insert(name.clone(), RawMaterial::File { image: img.clone() });
                }
            }
        }
    }
    (out, declarations)
}

/// Разбор пары файлов игры без кэша.
pub fn load_uncached(game_dir: &Path) -> Result<HudAtlas> {
    let hud = game_dir.join("data").join("hud");
    let mat_path = hud.join("hud.mat");
    let tex_path = hud.join("hud.tex");
    let mat_text = cp1251_to_string(
        &fs::read(&mat_path).with_context(|| format!("чтение {}", mat_path.display()))?,
    );
    let tex_text = cp1251_to_string(
        &fs::read(&tex_path).with_context(|| format!("чтение {}", tex_path.display()))?,
    );

    let mut libs = BTreeMap::new();
    for (name, rel) in parse_hud_tex(&tex_text) {
        let image = resolve_game_path(game_dir, &rel);
        let (width, height) = bmp::read_size(&image).unwrap_or((0, 0));
        libs.insert(
            name.clone(),
            HudLib {
                name,
                image,
                width,
                height,
            },
        );
    }

    let mut materials = BTreeMap::new();
    let mut unknown_libs = Vec::new();
    let (raw_materials, declarations) = parse_hud_mat(&mat_text);
    for (name, raw) in raw_materials {
        match raw {
            RawMaterial::Atlas {
                lib,
                coord: [x, y, w, h],
                declared,
            } => {
                let Some(l) = libs.get(&lib) else {
                    unknown_libs.push(name);
                    continue;
                };
                // Размер BMP не прочитался — верим объявленному (без копии
                // текстур нарезка всё равно не понадобится).
                let actual = if l.width == 0 || l.height == 0 {
                    declared
                } else {
                    (l.width, l.height)
                };
                materials.insert(
                    name,
                    HudMaterial::Atlas(HudRect {
                        lib,
                        image: l.image.clone(),
                        x,
                        y,
                        w,
                        h,
                        declared,
                        broken: actual != declared,
                    }),
                );
            }
            RawMaterial::File { image } => {
                materials.insert(
                    name,
                    HudMaterial::File {
                        image: resolve_game_path(game_dir, &image),
                    },
                );
            }
        }
    }
    Ok(HudAtlas {
        libs,
        materials,
        unknown_libs,
        declarations,
    })
}

/// Ключ кэша: длина и время правки `hud.mat` (обновление игры инвалидирует).
fn stamp(path: &Path) -> (u64, u64) {
    let Ok(md) = fs::metadata(path) else {
        return (0, 0);
    };
    let mtime = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    (md.len(), mtime)
}

/// Разбор с кэшем в `asset-cache/hud-atlas.bin` (в git не идёт — как и все
/// производные от ассетов GSC).
pub fn load(game_dir: &Path) -> Result<HudAtlas> {
    let key = stamp(&game_dir.join("data").join("hud").join("hud.mat"));
    let cache_file = crate::cache_dir().join("hud-atlas.bin");
    if let Ok(bytes) = fs::read(&cache_file) {
        if let Ok((((ver, cached_key), atlas), _)) = bincode::serde::decode_from_slice::<
            ((u32, (u64, u64)), HudAtlas),
            _,
        >(&bytes, bincode::config::standard())
        {
            if ver == HUD_CACHE_VERSION && cached_key == key {
                return Ok(atlas);
            }
        }
    }
    let atlas = load_uncached(game_dir)?;
    let dir = crate::cache_dir();
    if fs::create_dir_all(&dir).is_ok() {
        if let Ok(bytes) = bincode::serde::encode_to_vec(
            ((HUD_CACHE_VERSION, key), &atlas),
            bincode::config::standard(),
        ) {
            let _ = fs::write(&cache_file, bytes);
        }
    }
    Ok(atlas)
}

/// База + кэш раскодированных BMP-атласов: «спрайт по имени материала».
///
/// Атласы декодируются лениво и по одному разу: `tex03` — 4 МБ RGBA,
/// `icons` — 2 МБ, а весь игровой HUD живёт ровно в этих двух.
#[derive(Debug, Default)]
pub struct HudSprites {
    atlas: HudAtlas,
    decoded: HashMap<PathBuf, Option<BmpImage>>,
}

impl HudSprites {
    pub fn new(atlas: HudAtlas) -> Self {
        HudSprites {
            atlas,
            decoded: HashMap::new(),
        }
    }

    /// Разбор из папки игры (с кэшем).
    pub fn load(game_dir: &Path) -> Result<Self> {
        Ok(HudSprites::new(load(game_dir)?))
    }

    pub fn atlas(&self) -> &HudAtlas {
        &self.atlas
    }

    pub fn size(&self, material: &str) -> Option<(u32, u32)> {
        self.atlas.size(material)
    }

    /// Пиксели материала: вырезка из атласа либо самостоятельная картинка.
    /// `None` — материала нет, он битый ([`HudRect::broken`]) либо файл не
    /// читается.
    pub fn sprite(&mut self, material: &str) -> Option<BmpImage> {
        match self.atlas.materials.get(material)?.clone() {
            HudMaterial::Atlas(r) if !r.broken => {
                let img = self.decode(&r.image)?;
                let cut = img.crop(r.x, r.y, r.w, r.h);
                (cut.width > 0 && cut.height > 0).then_some(cut)
            }
            HudMaterial::Atlas(_) => None,
            HudMaterial::File { image } => self.decode(&image).cloned(),
        }
    }

    /// Спрайт состояния кнопки (см. [`HudAtlas::button_material`]).
    pub fn button_sprite(&mut self, base: &str, state: &str) -> Option<BmpImage> {
        let name = self.atlas.button_material(base, state)?;
        self.sprite(&name)
    }

    fn decode(&mut self, path: &Path) -> Option<&BmpImage> {
        self.decoded
            .entry(path.to_path_buf())
            .or_insert_with(|| fs::read(path).ok().and_then(|b| bmp::decode_bmp(&b).ok()))
            .as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::find_game_dir;

    const SAMPLE: &str = "\
section.begin
   Material : struct.begin
      name = loaddummy
   struct.end
section.end
section.begin {refurl=.\\data\\hud\\ref\\reflibmat.mat}
   Material.Name = resourcepanel.background
   Material.LibTextureName = tex03
   Material.TextureCoord.ImageH = 512
   Material.TextureCoord.CoordX = 386
   Material.TextureCoord.CoordY = 183
   Material.TextureCoord.CoordW = 1159
   Material.TextureCoord.CoordH = 58
section.end
//section.begin {refurl=.\\data\\hud\\ref\\refmat.mat}
//   Material.Name = img.cossack
//   Material.Texture.image = .\\data\\hud\\textures\\ui\\cossack.bmp
//section.end
section.begin {refurl=.\\data\\hud\\ref\\refmat.mat}
   Material.Name = misc.blank
   Material.Texture.image = .\\data\\hud\\textures\\ui\\blank.bmp
section.end
";

    #[test]
    fn mat_shapes() {
        let (m, declarations) = parse_hud_mat(SAMPLE);
        assert_eq!(declarations, 2);
        assert_eq!(
            m.len(),
            2,
            "loaddummy и комментарии не должны попасть: {m:?}"
        );
        assert_eq!(
            m.get("resourcepanel.background"),
            Some(&RawMaterial::Atlas {
                lib: "tex03".into(),
                coord: [386, 183, 1159, 58],
                // ImageW не задан — дефолт прототипа
                declared: (DEFAULT_IMAGE_SIZE, 512),
            })
        );
        assert!(matches!(
            m.get("misc.blank"),
            Some(RawMaterial::File { .. })
        ));
        assert!(!m.contains_key("img.cossack"), "комментарий попал в базу");
    }

    #[test]
    fn tex_shapes() {
        let t = parse_hud_tex(
            "section.begin\n   LibTextureName = tex01\n   image = .\\data\\hud\\textures\\ui\\tex01.bmp\nsection.end\n",
        );
        assert_eq!(
            t.get("tex01").map(String::as_str),
            Some(".\\data\\hud\\textures\\ui\\tex01.bmp")
        );
    }

    /// Гейт спеки `docs/spec/hud.md` §9.1-9.3 на реальной Steam-копии.
    #[test]
    fn hud_atlas_from_real_game() {
        let Ok(dir) = find_game_dir(None) else {
            eprintln!("hud_atlas_from_real_game: игра не найдена, тест пропущен");
            return;
        };
        let atlas = load_uncached(&dir).expect("разбор hud.mat");
        let c = atlas.counts();
        eprintln!(
            "hud.mat: объявлений {}, имён {} (атласных {}, файловых {}, битых {}), lib {}",
            atlas.declarations,
            c.total,
            c.atlas,
            c.file,
            c.broken,
            atlas.libs.len()
        );
        // Спека §3.1 считает ОБЪЯВЛЕНИЯ (841 = 869 строк grep − 28
        // закомментированных). Имён на 8 меньше: `old.combobox.*`,
        // `old.scroller*` объявлены дважды с разными прямоугольниками —
        // побеждает последнее, как в библиотеке материалов движка.
        assert_eq!(atlas.declarations, 841, "объявлений Material.Name");
        assert_eq!(c.total, 833, "уникальных имён материалов");
        assert_eq!(c.atlas, 824, "атласных материалов (832 объявления)");
        assert_eq!(c.file, 9, "материалов-картинок");
        assert_eq!(c.broken, 11, "материалов с битым ImageW/ImageH");
        assert!(
            atlas.unknown_libs.is_empty(),
            "материалы с неизвестным lib: {:?}",
            atlas.unknown_libs
        );
        // Спека §2 говорит «20 записей», но в файле их 24 — по одной на BMP.
        assert_eq!(atlas.libs.len(), 24, "записей hud.tex");

        let rect = |n: &str| atlas.rect(n).unwrap_or_else(|| panic!("нет {n}"));
        let r = rect("resourcepanel.background");
        assert_eq!(
            (r.lib.as_str(), r.x, r.y, r.w, r.h),
            ("tex03", 386, 183, 1159, 58)
        );
        let r = rect("icons.bld.mil");
        assert_eq!(
            (r.lib.as_str(), r.x, r.y, r.w, r.h),
            ("icons", 46, 0, 46, 46)
        );
        let r = rect("btn.menu.normal");
        assert_eq!(
            (r.lib.as_str(), r.x, r.y, r.w, r.h),
            ("tex03", 1563, 180, 204, 41)
        );
        let r = rect("unitpanel.leftbackground");
        assert_eq!(
            (r.lib.as_str(), r.x, r.y, r.w, r.h),
            ("tex03", 0, 27, 209, 142)
        );

        // Битые материалы §3.3 — ровно этот список, и они не отдаются наружу.
        let mut broken: Vec<&str> = atlas
            .materials
            .iter()
            .filter(|(_, m)| m.rect().is_some_and(|r| r.broken))
            .map(|(n, _)| n.as_str())
            .collect();
        broken.sort_unstable();
        assert_eq!(
            broken,
            [
                "btn.56x56.frame",
                "btn.56x56.highlight",
                "btn.56x56.placer",
                "controlpanel.buttons.background",
                "controlpanel.buttons.background.rightborder",
                "controlpanel.info.background",
                "pbar.dragon",
                "pbar.progress",
                "pbar.progress.background",
                "pbar.progress.flip",
                "pbar.progress.flip.highlight",
            ]
        );
        assert!(
            atlas.rect("btn.56x56.frame").is_none(),
            "битый материал отдан"
        );
        assert!(atlas.size("btn.56x56.frame").is_none());

        // Кнопка ищется по суффиксам: материала btn.menu нет, есть btn.menu.*
        assert!(atlas.get("btn.menu").is_none());
        assert_eq!(
            atlas.button_material("btn.menu", ".hover"),
            Some("btn.menu.hover".into())
        );
        assert_eq!(
            atlas.button_material("btn.menu", ".checked"),
            Some("btn.menu.normal".into()),
            "нет .checked — откат на .normal"
        );

        // Нарезка реальных пикселей.
        let mut sprites = HudSprites::new(atlas);
        let bar = sprites.sprite("resourcepanel.background").expect("полоса");
        assert_eq!((bar.width, bar.height), (1159, 58));
        let icon = sprites.sprite("icons.bld.mil").expect("мельница");
        assert_eq!((icon.width, icon.height), (46, 46));
        assert!(sprites.sprite("btn.56x56.frame").is_none());
        let blank = sprites.sprite("misc.blank").expect("misc.blank");
        assert_eq!((blank.width, blank.height), (64, 64));
    }
}
