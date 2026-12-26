//! Земля: набор блоков сезона (`terrain.presets`) и БАЗОВЫЙ УЗОР карты
//! (`data/gen/bitmap/ext/tile_lowground.bmp`, `tile_highground.bmp`).
//!
//! Оригинал красит землю в три приёма (`generatemap.inc:775-798`): правило
//! уклона `TextureMap` (пляж и камень), сглаживание стыков `SmoothTiles` и
//! только в конце `LoadTextureTerrainFromBitmap` — базовый узор из двух
//! НАРИСОВАННЫХ картинок 320×320×24. Значим в них один канал `R`, индекс
//! блока = `R div 2` (`loadtextureterrainfrombitmap.inc:33-36`), а сам блок
//! берётся из набора сезона по ПОРЯДКОВОМУ номеру (`terrain.presets`, набор
//! `Summer` — 129 блоков, `Winter` зеркален и стоит на тех же местах).
//!
//! Именно этот проход и делает землю оригинала пёстрой: в `tile_lowground`
//! 50.3 % `grass1`, 19.3 % `test8`, 10.6 % `test7`, дальше по мелочи —
//! 13 795 связных пятен с медианой в две клетки (замер разведки N-R10,
//! `docs/spec/revision-mapgen-vs-sim.md` §3.7).

use crate::bmp;
use std::collections::BTreeMap;
use std::path::Path;

mod smooth;
pub use smooth::{smooth_groups, SmoothGroup, SmoothTile};

/// Набор блоков лета — единственный, который до нас пока доезжает (зима —
/// кирпич N-K43).
pub const SUMMER: &str = "Summer";

/// Блоки набора по порядковому номеру: `blocks[i]` — имя блока с индексом
/// `i`, пустая строка — индекс без блока.
///
/// Разбор текста, чтобы тест не зависел от копии игры.
pub fn parse_preset_blocks(text: &str, set: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur: Option<String> = None;
    let mut in_blocks = false;
    for line in text.lines() {
        let t = line.trim();
        if t == "section.begin" {
            cur = None;
            in_blocks = false;
            continue;
        }
        if let Some(v) = value_of(t, "SetName") {
            cur = Some(v.to_string());
            continue;
        }
        if t.starts_with("Blocks") && t.contains("struct.begin") {
            in_blocks = cur.as_deref() == Some(set);
            continue;
        }
        if t == "struct.end" {
            if in_blocks {
                break; // набор кончился, дальше идут другие сезоны
            }
            continue;
        }
        if in_blocks {
            if let Some(v) = value_of(t, "[*].TileBlock") {
                out.push(v.to_string());
            }
        }
    }
    out
}

/// `ключ = значение` строки GSC-конфига.
fn value_of<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(key)?.trim_start();
    Some(rest.strip_prefix('=')?.trim())
}

/// Блоки набора из копии игры.
pub fn preset_blocks(dir: &Path, set: &str) -> Vec<String> {
    let path = dir
        .join("data")
        .join("terrain")
        .join("tiles")
        .join("terrain.presets");
    match std::fs::read_to_string(&path) {
        Ok(text) => parse_preset_blocks(&text, set),
        Err(_) => Vec::new(),
    }
}

/// Параметры блока диффузного атласа схемы tsDouble. Rows задаёт шаг
/// по U, Cols по V. TileSize сокращается при нормировке координат
/// (cossacks.exe:0x00544274–0x0054428b, 0x00813235–0x008132c3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileLayout {
    pub rows: u32,
    pub cols: u32,
    pub tile_size: u32,
}

impl Default for TileLayout {
    fn default() -> Self {
        // terrain/ref/reftile.lib:3,7–9 — tsDouble, числовые поля закомментированы.
        // cossacks.exe:0x005446dc–0x005446ed, 0x00544726–0x00544755.
        Self {
            rows: 8,
            cols: 8,
            tile_size: 64,
        }
    }
}

impl TileLayout {
    fn apply(&mut self, line: &str) {
        // Rows и Cols — байты. При некорректном делителе сохраняем
        // унаследованное значение, чтобы координаты оставались конечными.
        let count = |key| value_of(line, key)?.parse::<std::num::NonZeroU8>().ok();
        if let Some(n) = count("Rows") {
            self.rows = n.get().into();
        } else if let Some(n) = count("Cols") {
            self.cols = n.get().into();
        } else if let Some(n) =
            value_of(line, "TileSize").and_then(|s| s.parse::<std::num::NonZeroU32>().ok())
        {
            self.tile_size = n.get();
        }
    }
}

fn parse_tile_layouts(tiles: &str, template: &str) -> BTreeMap<String, TileLayout> {
    // Все секции поставки используют один шаблон (tiles.lib:1,52,475).
    let mut base = TileLayout::default();
    for line in template.lines() {
        base.apply(line.trim());
    }
    let mut blocks = BTreeMap::new();
    let mut name = "";
    let mut layout = base;
    for line in tiles.lines().map(str::trim) {
        if line.starts_with("section.begin") {
            name = "";
            layout = base;
        } else if line == "section.end" {
            if !name.is_empty() {
                blocks.insert(name.to_owned(), layout);
                name = "";
            }
        } else if let Some(value) = value_of(line, "TileBlockName") {
            name = value;
        } else {
            layout.apply(line);
        }
    }
    blocks
}

/// Сетки по имени блока из terrain.presets. Файлы DDS могут быть общими
/// для разных сеток (tiles.mat:107–108,215–220).
pub fn tile_layouts(dir: &Path) -> BTreeMap<String, TileLayout> {
    let terrain = dir.join("data/terrain");
    let Ok(tiles) = std::fs::read_to_string(terrain.join("tiles/tiles.lib")) else {
        return BTreeMap::new();
    };
    let template = std::fs::read_to_string(terrain.join("ref/reftile.lib")).unwrap_or_default();
    parse_tile_layouts(&tiles, &template)
}

/// Базовый узор земли: два поля индексов блоков размером с картинку.
#[derive(Debug, Clone)]
pub struct GroundPattern {
    pub w: u32,
    pub h: u32,
    /// Узор для вершин НИЖЕ `cLowHeight` (`tile_lowground.bmp`).
    low: Vec<u8>,
    /// Узор для вершин выше или равных (`tile_highground.bmp`).
    high: Vec<u8>,
}

/// Порог выбора картинки: `const cLowHeight = 0.1`
/// (`loadtextureterrainfrombitmap.inc:4`).
pub const LOW_HEIGHT: f32 = 0.1;

impl GroundPattern {
    /// Индекс блока для клетки: пиксель берётся БЕЗ растяжения и с зажимом по
    /// краю — `GetBitmapPixel(bitmap, Min(x, width-1), Min(y, height-1), …)`
    /// (`loadtextureterrainfrombitmap.inc:32`).
    pub fn index(&self, x: u32, y: u32, high: bool) -> u8 {
        let px = x.min(self.w.saturating_sub(1));
        let py = y.min(self.h.saturating_sub(1));
        let i = (py * self.w + px) as usize;
        let src = if high { &self.high } else { &self.low };
        src.get(i).copied().unwrap_or(0)
    }

    /// Состав узора числом — по нему видно, доехала ли картинка.
    pub fn histogram(&self, high: bool) -> Vec<(u8, u32)> {
        let src = if high { &self.high } else { &self.low };
        let mut n = [0u32; 256];
        for &i in src {
            n[i as usize] += 1;
        }
        let mut out: Vec<(u8, u32)> = (0..=255u8)
            .filter(|&i| n[i as usize] > 0)
            .map(|i| (i, n[i as usize]))
            .collect();
        out.sort_by_key(|&(_, c)| std::cmp::Reverse(c));
        out
    }
}

/// Индексы блоков из картинки: значим только `R`, индекс = `R div 2`.
fn indices(img: &bmp::BmpImage) -> Vec<u8> {
    img.rgba.chunks_exact(4).map(|px| px[0] / 2).collect()
}

/// Базовый узор из копии игры. `None` — картинок нет или они разного размера
/// (тогда земля остаётся травой, как было до переноса).
pub fn ground_pattern(dir: &Path) -> Option<GroundPattern> {
    let read = |name: &str| -> Option<bmp::BmpImage> {
        let path = dir
            .join("data")
            .join("gen")
            .join("bitmap")
            .join("ext")
            .join(name);
        let bytes = std::fs::read(path).ok()?;
        bmp::decode_bmp(&bytes).ok()
    };
    let low = read("tile_lowground.bmp")?;
    let high = read("tile_highground.bmp")?;
    if low.width != high.width || low.height != high.height {
        return None;
    }
    Some(GroundPattern {
        w: low.width,
        h: low.height,
        low: indices(&low),
        high: indices(&high),
    })
}

/// Атлас альфа-масок стыка (`data/terrain/tiles/textures/alpha.bmp`).
///
/// Земля оригинала рисуется СЛОЯМИ: фрагментник террейна берёт цвет из
/// текстуры блока, а альфу — из маски по второму набору UV
/// (`data/shaders/obj/hf.pvl.smx3.frag:13-14`). Размер сетки масок читает
/// движок: `AlphaRows = 8`, `AlphaCols = 4`, `AlphaTileSize = 64`
/// (умолчания в разборе описания блока, `cossacks.exe` FUN_00544548
/// @ 0x00544548) — то есть 8 клеток по горизонтали и 4 по вертикали при
/// картинке 512×256.
pub const ALPHA_COLS: u32 = 8;
pub const ALPHA_ROWS: u32 = 4;
pub const ALPHA_TILE: u32 = 64;

/// Столбец и строка маски от левого верхнего угла декодированного атласа.
/// Веса углов ЛВ, ПВ, ЛН, ПН равны 8, 4, 2, 1 (cossacks.exe:0x813125–145).
/// Таблица 0x8f5d00 использует младший бит варианта, номер раскладывается
/// по столбцам (0x50daec–db04, 0x8132ff–327). Пары битов внутри каждой
/// оси меняются местами. Поворот на 180° клиент задаёт в UV самой клетки
/// (0x81336a–380, 0x812c94–cb2).
///
/// Для кода 15 возвращаем пустую клетку. Выбор сплошной маски 0 вместо 15
/// относится к сборке слоёв (0x8132c9–2f6).
pub fn mask_cell(corners: u8, variant: u8) -> (u32, u32) {
    let m = u32::from(corners);
    let col = 4 * u32::from(variant & 1) + 2 * ((m >> 2) & 1) + ((m >> 3) & 1);
    let row = 2 * (m & 1) + ((m >> 1) & 1);
    (col, row)
}

/// Атлас масок из копии игры. `None` — картинки нет.
///
/// `alpha.bmp` — ВОСЬМИБИТНЫЙ BMP с палитрой (512×256, `biClrUsed = 254`), и
/// материал берёт из него именно яркость: `imagealpha = tiaAlphaFromIntensity`,
/// `textureformat = tfAlpha` (`data/terrain/ref/reftilealpha.mat:30-35`).
/// Поэтому картинка едет через [`bmp::decode_bmp8_alpha`], а яркость кладётся
/// СРАЗУ И В ЦВЕТ, И В АЛЬФУ: фрагментник оригинала читает у маски только `.a`
/// (`data/shaders/obj/hf.pvl.smx3.frag:14`), а наш загрузчик текстуры берёт
/// канал `R` — так оба получают одно и то же число.
///
/// До 2026-09-04 разбора 8 bpp не было вовсе, `decode_bmp` отвечал ошибкой, и
/// клиент молча выбрасывал КАЖДЫЙ слой стыка (кирпич N-K130).
pub fn alpha_atlas(dir: &Path) -> Option<bmp::BmpImage> {
    let path = dir
        .join("data")
        .join("terrain")
        .join("tiles")
        .join("textures")
        .join("alpha.bmp");
    let bytes = std::fs::read(path).ok()?;
    bmp::decode_bmp8_alpha(&bytes)
        .map(|a| bmp::BmpImage {
            width: a.width,
            height: a.height,
            rgba: a.alpha.iter().flat_map(|&v| [v, v, v, v]).collect(),
        })
        // Не 8 bpp (переделка мода) — обычный разбор, альфа там своя.
        .or_else(|_| bmp::decode_bmp(&bytes))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_layouts_inherit_each_axis_independently() {
        let template = "//Rows = 16\n  Rows = 6\nCols = 3\nTileSize = 32";
        let blocks = parse_tile_layouts(
            "section.begin {refurl=example}\nRows = 5\nTileBlockName = a\nsection.end\n\
             section.begin\nTileBlockName = b\n//Rows = 4\nCols = 2\nTileSize = 128\nsection.end\n\
             section.begin\nTileBlockName = c\nRows = 0\nCols = 256\nTileSize = -1\nsection.end",
            template,
        );
        let sizes = |layout: TileLayout| (layout.rows, layout.cols, layout.tile_size);
        assert_eq!(sizes(blocks["a"]), (5, 3, 32));
        assert_eq!(sizes(blocks["b"]), (6, 2, 128));
        assert_eq!(sizes(blocks["c"]), (6, 3, 32));
        let defaults = parse_tile_layouts(
            "section.begin\nTileBlockName = a\nCols = -1\nRows = bad\nTileSize = 0\nsection.end",
            "//Rows = 16\n//Cols = 16",
        );
        assert_eq!(sizes(defaults["a"]), (8, 8, 64));
    }

    #[test]
    fn tile_layouts_match_every_shipped_block_and_dds() {
        use std::io::Read;

        let Ok(dir) = crate::find_game_dir(None) else {
            return;
        };
        let layouts = tile_layouts(&dir);
        assert_eq!(layouts.len(), 245);
        let materials: BTreeMap<_, _> =
            crate::text::parse_mat_file(&dir, &dir.join("data/terrain/tiles/tiles.mat"))
                .into_iter()
                .collect();
        for (name, layout) in &layouts {
            // tiles.lib:53–74,329–338,476–497. test10_winter и test11_winter
            // (строки 752,755) не наследуют параметры летних одноимённых блоков.
            let (cells, tile_size) = match name.as_str() {
                "sand1" | "sand2" | "sand3" | "sand4" | "sand1_winter" | "sand2_winter"
                | "sand3_winter" | "sand4_winter" => (2, 64),
                "test10" => (16, 128),
                "test11" => (32, 128),
                _ => (8, 64),
            };
            assert_eq!(
                (layout.rows, layout.cols, layout.tile_size),
                (cells, cells, tile_size),
                "{name}"
            );
            // Проверяем реальную ссылку материала, включая зимние подстановки.
            // tiles.mat:107–120,215–228,327–332,558–571.
            let texture = materials[name].texture.as_ref().unwrap();
            let mut header = [0; 20];
            std::fs::File::open(texture)
                .unwrap()
                .read_exact(&mut header)
                .unwrap();
            assert_eq!(&header[..4], b"DDS ", "{name}");
            let height = u32::from_le_bytes(header[12..16].try_into().unwrap());
            let width = u32::from_le_bytes(header[16..20].try_into().unwrap());
            let side = match name.as_str() {
                "sand1" | "sand2" | "sand1f" | "sand1s" | "sand2f" | "sand2s" => 256,
                _ => 1024,
            };
            assert_eq!((width, height), (side, side), "{name}");
        }
    }

    const PRESETS: &str = "\
section.begin
   SetName = Summer
   WaterSet = Summer
   DefaultIndex = 0
   Blocks : struct.begin
      [*].TileBlock = grass1
      [*].TileBlock = grass2
      [*].TileBlock = grass3
   struct.end
   Roads : struct.begin
      [*].TileBlock = ground1
   struct.end
section.end
section.begin
   SetName = Winter
   Blocks : struct.begin
      [*].TileBlock = grass1_winter
   struct.end
section.end
";

    #[test]
    fn preset_blocks_are_read_in_order_of_the_set() {
        let s = parse_preset_blocks(PRESETS, SUMMER);
        assert_eq!(s, vec!["grass1", "grass2", "grass3"]);
        let w = parse_preset_blocks(PRESETS, "Winter");
        assert_eq!(w, vec!["grass1_winter"]);
        assert!(parse_preset_blocks(PRESETS, "Autumn").is_empty());
    }

    /// Таблица номеров клеток из самого движка: `DAT_008f5d00`
    /// (`cossacks.exe`, секция DATA, файловое смещение 0x4f4f00) — шестнадцать
    /// пар «код углов → номер клетки», по паре на вариант; читает её
    /// `FUN_0050daec` @ 0x0050daec.
    const ENGINE_CELL: [u8; 32] = [
        0, 16, 2, 18, 1, 17, 3, 19, 8, 24, 10, 26, 9, 25, 11, 27, 4, 20, 6, 22, 5, 21, 7, 23, 12,
        28, 14, 30, 13, 29, 15, 31,
    ];

    #[test]
    fn mask_cell_matches_both_variants_for_each_corner_code() {
        for corners in 0..16u8 {
            for variant in 0..2u8 {
                let n = u32::from(ENGINE_CELL[usize::from(corners) * 2 + usize::from(variant)]);
                let expected = (n / ALPHA_ROWS, n % ALPHA_ROWS);
                assert_eq!(
                    mask_cell(corners, variant),
                    expected,
                    "код {corners}, вариант {variant}"
                );
                assert_eq!(mask_cell(corners, variant | 0xfe), expected);
            }
        }
    }

    /// Живой `alpha.bmp` игры: ВОСЬМИБИТНЫЙ BMP с палитрой, и разбор обязан
    /// брать яркость ПАЛИТРЫ, а не индекс (202 записи из 254 им не равны).
    /// До кирпича N-K130 файл не разбирался вовсе, и клиент выбрасывал каждый
    /// слой стыка.
    #[test]
    fn alpha_atlas_of_the_original_is_an_eight_bit_palette_bmp() {
        let Ok(dir) = crate::find_game_dir(None) else {
            return; // копии игры нет — тест-наблюдатель молчит
        };
        let path = dir
            .join("data")
            .join("terrain")
            .join("tiles")
            .join("textures")
            .join("alpha.bmp");
        let Ok(bytes) = std::fs::read(&path) else {
            return;
        };
        assert_eq!(u16::from_le_bytes([bytes[28], bytes[29]]), 8, "bpp");
        let clr_used = u32::from_le_bytes([bytes[46], bytes[47], bytes[48], bytes[49]]);
        assert_eq!(clr_used, 254, "biClrUsed");
        let img = alpha_atlas(&dir).expect("маска стыка обязана разбираться");
        assert_eq!(img.width, ALPHA_COLS * ALPHA_TILE);
        assert_eq!(img.height, ALPHA_ROWS * ALPHA_TILE);
        // Яркость едет и в цвет, и в альфу: фрагментник оригинала читает `.a`
        // (`hf.pvl.smx3.frag:14`), наш загрузчик текстуры — канал `R`.
        assert!(img
            .rgba
            .chunks_exact(4)
            .all(|p| p[0] == p[1] && p[1] == p[2] && p[2] == p[3]));
        let at = |x: u32, y: u32| img.rgba[((y * img.width + x) * 4) as usize];
        // Середина сплошной клетки нижнего слоя: индекс в файле 253, а
        // яркость палитры 255 — вот она, непрямая палитра, на живом файле.
        let data_off = u32::from_le_bytes([bytes[10], bytes[11], bytes[12], bytes[13]]) as usize;
        let raw =
            |x: u32, y: u32| bytes[data_off + ((img.height - 1 - y) * img.width + x) as usize];
        assert_eq!(raw(32, 32), 253);
        assert_eq!(at(32, 32), 255);
        // Клетка кода 15 пуста — движок и подменяет её нулевой (сплошной).
        let (fx, fy) = mask_cell(15, 0);
        assert_eq!(at(fx * ALPHA_TILE + 32, fy * ALPHA_TILE + 32), 0);
    }

    /// N-C117 §4. Поворот UV на 180° переносит каждый угол в противоположную
    /// четверть исходной BMP. У обоих вариантов выбраны одни и те же углы,
    /// но рисунок перехода разный.
    #[test]
    fn alpha_atlas_of_the_original_matches_the_corner_code() {
        let Ok(dir) = crate::find_game_dir(None) else {
            return;
        };
        let img = alpha_atlas(&dir).expect("ожидается штатный alpha.bmp");
        assert_eq!(img.width, ALPHA_COLS * ALPHA_TILE);
        assert_eq!(img.height, ALPHA_ROWS * ALPHA_TILE);
        let half = ALPHA_TILE / 2;
        let quarter = |code, variant, qx: u32, qy: u32| -> u32 {
            let (cx, cy) = mask_cell(code, variant);
            let x0 = cx * ALPHA_TILE + (1 - qx) * half;
            let y0 = cy * ALPHA_TILE + (1 - qy) * half;
            let mut sum = 0;
            for y in y0..y0 + half {
                for x in x0..x0 + half {
                    sum += u32::from(img.rgba[((y * img.width + x) * 4 + 3) as usize]);
                }
            }
            sum
        };
        for variant in 0..2 {
            for (bit, x, y) in [(8, 0, 0), (4, 1, 0), (2, 0, 1), (1, 1, 1)] {
                assert_eq!(quarter(0, variant, x, y), 255 * half * half);
                assert_eq!(quarter(15, variant, x, y), 0);
                for code in 1..15 {
                    let sum = quarter(code, variant, x, y);
                    // Границы сумм по 32×32 пикселям (alpha.bmp, N-C117 §4).
                    let matches = if code & bit != 0 {
                        sum >= 162_800
                    } else {
                        sum <= 141_093
                    };
                    assert!(
                        matches,
                        "код {code}, вариант {variant}, угол {bit}, сумма {sum}"
                    );
                }
            }
        }
    }

    /// `tex := r div 2` (`loadtextureterrainfrombitmap.inc:36`): замер
    /// картинки оригинала даёт `R = 158` → индекс 79 → блок `test8`.
    #[test]
    fn index_is_red_halved_and_clamped_to_the_edge() {
        let p = GroundPattern {
            w: 2,
            h: 2,
            low: vec![158 / 2, 0, 2 / 2, 156 / 2],
            high: vec![14 / 2, 14 / 2, 14 / 2, 14 / 2],
        };
        assert_eq!(p.index(0, 0, false), 79);
        assert_eq!(p.index(1, 1, false), 78);
        assert_eq!(p.index(0, 1, false), 1);
        // Зажим по краю: клетка за картинкой берёт крайний пиксель.
        assert_eq!(p.index(9, 9, false), 78);
        assert_eq!(p.index(0, 0, true), 7);
    }
}
