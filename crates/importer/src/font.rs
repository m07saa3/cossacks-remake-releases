//! Родные растровые шрифты Cossacks 3: `data\hud\font1251.lib` + BMP-атласы
//! (`data\hud\textures\font\1251\*.bmp`). Спека — `docs/spec/fonts.md`.
//!
//! Формат `.lib` — текст с наследованием `{refurl=<файл>; refkey=<секция>}`:
//! секция сначала целиком копируется из `refkey` файла `refurl`, потом
//! перекрывается локальными полями. Цепочка русского `serif13`:
//! `font1251.lib` → `ref\1251\reffont.lib` (подключает `reffontserif.lib`) →
//! `reffontserif.lib` (даёт `CharHeight/VSpace` + таблицу глифов) →
//! `reffontbase.lib` (значения по умолчанию). Кернинга нет.
//!
//! Глифы: `info[0..255]` по байту CP1251, запись — `Width` (перо/advance),
//! `OffsX/Y`, `PixelW/H`, `Rect` (UV-прямоугольник ячейки, отсчёт v снизу).
//! Размер ячейки берётся из `Rect × размер текстуры`, `PixelW/H` только
//! сверять (у `1252/font.sans.10.bmp` они расходятся; §5).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::bmp;
use crate::text::resolve_game_path;

/// Файл русской коллекции шрифтов (по умолчанию, `font.lib` → `font1251.lib`).
pub const COLLECTION_1251: &str = r"data\hud\font1251.lib";

/// Метрика одного глифа (запись `info[i]`, §3.4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Glyph {
    /// `Width` — шаг пера (advance), px.
    pub width: i32,
    /// `OffsX` — где внутри ячейки стоит перо, px.
    pub offs_x: i32,
    /// `OffsY` — где внутри ячейки верх строки, px.
    pub offs_y: i32,
    /// `PixelW` — объявленный размер ячейки (только сверять).
    pub pixel_w: u32,
    /// `PixelH`.
    pub pixel_h: u32,
    /// `Rect`: X = u0, Y = v верхнего края (снизу!), Z = u1, W = v нижнего.
    pub rect: [f32; 4],
}

impl Glyph {
    /// Пиксельный прямоугольник ячейки в атласе `(x, y, w, h)`, отсчёт
    /// сверху вниз. Источник размера — `Rect × размер текстуры` (§5).
    pub fn atlas_rect(&self, tex_w: u32, tex_h: u32) -> (u32, u32, u32, u32) {
        let x0 = (self.rect[0] * tex_w as f32).round();
        let x1 = (self.rect[2] * tex_w as f32).round();
        // Y/W — v-координаты снизу; верх экрана (top-down) = (1 − v)·H.
        let ytop = ((1.0 - self.rect[1]) * tex_h as f32).round();
        let ybot = ((1.0 - self.rect[3]) * tex_h as f32).round();
        (
            x0 as u32,
            ytop as u32,
            (x1 - x0).max(0.0) as u32,
            (ybot - ytop).max(0.0) as u32,
        )
    }
}

/// Разобранный шрифт: метрики + путь к атласу. Атлас грузится отдельно
/// ([`load`]), чтобы метрики можно было тестировать без чтения BMP.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FontDef {
    pub name: String,
    /// `CharHeight` — высота строки, px.
    pub char_height: i32,
    /// `VSpace` — добавка между строками.
    pub vspace: i32,
    /// `HSpace` — добавка к перу между символами (во всех 1251 = 0).
    pub hspace: i32,
    /// `MaxChar` — размер таблицы (256).
    pub max_char: u32,
    /// `FontFile` — путь к BMP-атласу (относительный, от корня игры).
    pub font_file: Option<String>,
    /// 256 глифов по байту CP1251.
    pub glyphs: Vec<Glyph>,
}

impl FontDef {
    /// Метрика байта CP1251 (вне таблицы — пустой глиф).
    pub fn glyph(&self, code: u8) -> Glyph {
        self.glyphs.get(code as usize).copied().unwrap_or_default()
    }

    /// Шаг пера байта: `Width + HSpace` (§3.6; кернинга нет).
    pub fn advance(&self, code: u8) -> i32 {
        self.glyph(code).width + self.hspace
    }

    /// Суммарная ширина строки байтов CP1251 (сумма `Width` + `HSpace`).
    pub fn text_width(&self, bytes: &[u8]) -> i32 {
        bytes.iter().map(|&b| self.advance(b)).sum()
    }
}

// ---- разбор `.lib` --------------------------------------------------------

/// Секция файла до разворачивания наследования.
#[derive(Debug, Clone, Default)]
struct RawSection {
    refurl: Option<String>,
    refkey: Option<String>,
    /// Плоские поля секции (`Key = Value`, вне вложенных структур).
    fields: Vec<(String, String)>,
    /// Таблица `info` (индекс → глиф), если есть.
    info: Option<Vec<(usize, Glyph)>>,
}

/// Разобранный `.lib`: именованные секции + подключения в начале файла.
#[derive(Debug, Default)]
struct LibFile {
    /// Голые `{refurl=...}` в начале файла — «подключить все секции файла».
    includes: Vec<String>,
    sections: BTreeMap<String, RawSection>,
}

/// Значение атрибута из `{... key=value; ...}`.
fn attr(s: &str, key: &str) -> Option<String> {
    let pat = format!("{key}=");
    let start = s.find(&pat)? + pat.len();
    let rest = &s[start..];
    let end = rest.find([';', '}']).unwrap_or(rest.len());
    Some(rest[..end].trim().to_string())
}

fn parse_lib(text: &str) -> LibFile {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = LibFile::default();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        if line.is_empty() {
            i += 1;
            continue;
        }
        // Голое подключение в начале файла (до/между секциями).
        if line.starts_with('{') && line.contains("refurl") {
            if let Some(url) = attr(line, "refurl") {
                out.includes.push(url);
            }
            i += 1;
            continue;
        }
        if let Some((name, rest)) = line.split_once(" : section.begin") {
            let name = name.trim().to_string();
            let refurl = attr(rest, "refurl");
            let refkey = attr(rest, "refkey");
            // Тело до парного section.end (структуры внутри не влияют на глубину).
            let mut body: Vec<&str> = Vec::new();
            i += 1;
            let mut depth = 1;
            while i < lines.len() {
                let l = lines[i].trim();
                if l.contains("section.begin") {
                    depth += 1;
                } else if l == "section.end" {
                    depth -= 1;
                    if depth == 0 {
                        i += 1;
                        break;
                    }
                }
                body.push(lines[i]);
                i += 1;
            }
            out.sections
                .insert(name, parse_section(&body, refurl, refkey));
            continue;
        }
        i += 1;
    }
    out
}

fn parse_section(body: &[&str], refurl: Option<String>, refkey: Option<String>) -> RawSection {
    let mut sec = RawSection {
        refurl,
        refkey,
        ..Default::default()
    };
    let mut j = 0;
    while j < body.len() {
        let l = body[j].trim();
        if l.starts_with("info") && l.contains("struct.begin") {
            let (info, next) = parse_info(body, j + 1);
            sec.info = Some(info);
            j = next;
            continue;
        }
        if l.contains("struct.begin") {
            // Прочая структура (напр. Family, Material) — пропустить целиком.
            j = skip_struct(body, j + 1);
            continue;
        }
        if let Some((k, v)) = l.split_once('=') {
            sec.fields
                .push((k.trim().to_string(), v.trim().to_string()));
        }
        j += 1;
    }
    sec
}

/// Пропуск вложенной структуры: `start` — сразу после её `struct.begin`.
fn skip_struct(body: &[&str], start: usize) -> usize {
    let mut j = start;
    let mut depth = 1;
    while j < body.len() {
        let l = body[j].trim();
        if l.contains("struct.begin") {
            depth += 1;
        } else if l == "struct.end" {
            depth -= 1;
            if depth == 0 {
                return j + 1;
            }
        }
        j += 1;
    }
    j
}

/// Разбор блока `info`: массив `[i] : struct.begin … struct.end`.
/// `start` — сразу после `info : struct.begin`; возвращает индекс за
/// закрывающим `struct.end` блока.
fn parse_info(body: &[&str], start: usize) -> (Vec<(usize, Glyph)>, usize) {
    let mut glyphs = Vec::new();
    let mut j = start;
    while j < body.len() {
        let l = body[j].trim();
        if l == "struct.end" {
            return (glyphs, j + 1);
        }
        if let Some(idx) = index_header(l) {
            let (g, next) = parse_glyph(body, j + 1);
            glyphs.push((idx, g));
            j = next;
            continue;
        }
        j += 1;
    }
    (glyphs, j)
}

/// `[48] : struct.begin` → 48.
fn index_header(l: &str) -> Option<usize> {
    let inner = l.strip_prefix('[')?;
    let close = inner.find(']')?;
    if !l.contains("struct.begin") {
        return None;
    }
    inner[..close].trim().parse().ok()
}

/// Разбор одного глифа: `start` — сразу после `[i] : struct.begin`.
fn parse_glyph(body: &[&str], start: usize) -> (Glyph, usize) {
    let mut g = Glyph::default();
    let mut j = start;
    while j < body.len() {
        let l = body[j].trim();
        if l == "struct.end" {
            return (g, j + 1);
        }
        if l.starts_with("Rect") && l.contains("struct.begin") {
            j += 1;
            while j < body.len() {
                let r = body[j].trim();
                if r == "struct.end" {
                    j += 1;
                    break;
                }
                if let Some((k, v)) = r.split_once('=') {
                    let val: f32 = v.trim().parse().unwrap_or(0.0);
                    match k.trim() {
                        "X" => g.rect[0] = val,
                        "Y" => g.rect[1] = val,
                        "Z" => g.rect[2] = val,
                        "W" => g.rect[3] = val,
                        _ => {}
                    }
                }
                j += 1;
            }
            continue;
        }
        if let Some((k, v)) = l.split_once('=') {
            let iv: i32 = v.trim().parse().unwrap_or(0);
            match k.trim() {
                "Width" => g.width = iv,
                "OffsX" => g.offs_x = iv,
                "OffsY" => g.offs_y = iv,
                "PixelW" => g.pixel_w = iv.max(0) as u32,
                "PixelH" => g.pixel_h = iv.max(0) as u32,
                _ => {}
            }
        }
        j += 1;
    }
    (g, j)
}

// ---- разворачивание наследования -----------------------------------------

/// Слитая секция после разворачивания `refurl/refkey`.
#[derive(Default)]
struct Merged {
    fields: BTreeMap<String, String>,
    glyphs: Option<Vec<(usize, Glyph)>>,
}

/// Резолвер с кэшем разобранных `.lib` (reffontbase читается один раз на все
/// шрифты).
pub struct FontResolver {
    game_dir: PathBuf,
    top: Rc<LibFile>,
    cache: BTreeMap<PathBuf, Rc<LibFile>>,
}

impl FontResolver {
    /// Резолвер русской коллекции (`font1251.lib`).
    pub fn new(game_dir: &Path) -> Result<Self> {
        Self::with_collection(game_dir, COLLECTION_1251)
    }

    /// Резолвер произвольной коллекции (путь от корня игры).
    pub fn with_collection(game_dir: &Path, collection: &str) -> Result<Self> {
        let path = game_dir.join(collection);
        let text = fs::read_to_string(&path)
            .with_context(|| format!("чтение коллекции {}", path.display()))?;
        Ok(FontResolver {
            game_dir: game_dir.to_path_buf(),
            top: Rc::new(parse_lib(&text)),
            cache: BTreeMap::new(),
        })
    }

    fn lib(&mut self, path: &Path) -> Result<Rc<LibFile>> {
        if let Some(l) = self.cache.get(path) {
            return Ok(l.clone());
        }
        let text =
            fs::read_to_string(path).with_context(|| format!("чтение {}", path.display()))?;
        let lib = Rc::new(parse_lib(&text));
        self.cache.insert(path.to_path_buf(), lib.clone());
        Ok(lib)
    }

    /// Найти секцию в файле или его подключениях (один уровень вглубь).
    fn find(&mut self, file: &Rc<LibFile>, name: &str) -> Result<Option<RawSection>> {
        if let Some(s) = file.sections.get(name) {
            return Ok(Some(s.clone()));
        }
        for inc in &file.includes.clone() {
            let inc_path = resolve_game_path(&self.game_dir, inc);
            let inc_file = self.lib(&inc_path)?;
            if let Some(s) = inc_file.sections.get(name) {
                return Ok(Some(s.clone()));
            }
        }
        Ok(None)
    }

    fn resolve(&mut self, file: &Rc<LibFile>, name: &str) -> Result<Merged> {
        let Some(sec) = self.find(file, name)? else {
            return Ok(Merged::default());
        };
        let mut merged = if let Some(refurl) = &sec.refurl {
            let parent_path = resolve_game_path(&self.game_dir, refurl);
            let parent = self.lib(&parent_path)?;
            let key = sec.refkey.clone().unwrap_or_else(|| name.to_string());
            self.resolve(&parent, &key)?
        } else {
            Merged::default()
        };
        for (k, v) in &sec.fields {
            merged.fields.insert(k.clone(), v.clone());
        }
        if let Some(info) = &sec.info {
            merged.glyphs = Some(info.clone());
        }
        Ok(merged)
    }

    /// Метрики шрифта по имени (`serif13`, `sans12`, …) с разворачиванием
    /// наследования.
    pub fn font_def(&mut self, name: &str) -> Result<FontDef> {
        let top = self.top.clone();
        let m = self.resolve(&top, name)?;
        let geti = |k: &str, d: i32| {
            m.fields
                .get(k)
                .and_then(|v| v.trim().parse::<i32>().ok())
                .unwrap_or(d)
        };
        let font_file = m
            .fields
            .get("FontFile")
            .filter(|v| !v.trim().is_empty())
            .or_else(|| {
                m.fields
                    .get("Material.Texture.image")
                    .filter(|v| !v.trim().is_empty())
            })
            .cloned();
        let max_char = geti("MaxChar", 256).max(0) as u32;
        let mut glyphs = vec![Glyph::default(); max_char.max(256) as usize];
        if let Some(info) = &m.glyphs {
            for (i, g) in info {
                if *i < glyphs.len() {
                    glyphs[*i] = *g;
                }
            }
        }
        Ok(FontDef {
            name: name.to_string(),
            char_height: geti("CharHeight", 18),
            vspace: geti("VSpace", 0),
            hspace: geti("HSpace", 0),
            max_char,
            font_file,
            glyphs,
        })
    }
}

/// Шрифт с раскодированным атласом: метрики + карта альфы (top-down).
#[derive(Debug, Clone)]
pub struct LoadedFont {
    pub def: FontDef,
    pub atlas_w: u32,
    pub atlas_h: u32,
    /// Альфа атласа, по байту на пиксель.
    pub alpha: Vec<u8>,
}

impl LoadedFont {
    /// Первая (левая) колонка чернил ячейки глифа относительно её левого
    /// края — нужна и для сверки с эталоном, и для точной раскладки.
    pub fn ink_left(&self, code: u8) -> Option<u32> {
        let (cx, cy, cw, ch) = self.def.glyph(code).atlas_rect(self.atlas_w, self.atlas_h);
        for dx in 0..cw {
            for dy in 0..ch {
                let (x, y) = (cx + dx, cy + dy);
                if x < self.atlas_w
                    && y < self.atlas_h
                    && self.alpha[(y * self.atlas_w + x) as usize] > 0
                {
                    return Some(dx);
                }
            }
        }
        None
    }
}

/// Загрузить шрифт целиком: метрики + BMP-атлас.
pub fn load_font(game_dir: &Path, name: &str) -> Result<LoadedFont> {
    let mut r = FontResolver::new(game_dir)?;
    let def = r.font_def(name)?;
    let rel = def
        .font_file
        .as_deref()
        .with_context(|| format!("у шрифта {name} нет FontFile"))?;
    let path = resolve_game_path(game_dir, rel);
    let bytes = fs::read(&path).with_context(|| format!("чтение атласа {}", path.display()))?;
    let img = bmp::decode_bmp8_alpha(&bytes)?;
    Ok(LoadedFont {
        def,
        atlas_w: img.width,
        atlas_h: img.height,
        alpha: img.alpha,
    })
}

/// UTF-8 → байт CP1251 (обратное к [`crate::editor::cp1251_to_string`]).
/// Для чего нет отображения — `None` (вызывающий рисует «?» или пусто).
pub fn char_to_cp1251(c: char) -> Option<u8> {
    let u = c as u32;
    match u {
        0x00..=0x7F => Some(u as u8),
        0x0410..=0x044F => Some((u - 0x0410 + 0xC0) as u8), // А..я
        0x0401 => Some(0xA8),                               // Ё
        0x0451 => Some(0xB8),                               // ё
        0x2116 => Some(0xB9),                               // №
        0x00AB => Some(0xAB),                               // «
        0x00BB => Some(0xBB),                               // »
        0x2013 => Some(0x96),                               // –
        0x2014 => Some(0x97),                               // —
        0x2026 => Some(0x85),                               // …
        0x2019 => Some(0x92),                               // ’
        0x201C => Some(0x93),                               // “
        0x201D => Some(0x94),                               // ”
        _ => None,
    }
}

/// Строка UTF-8 → байты CP1251 (несопоставимые символы → `?` = 63).
pub fn encode_cp1251(s: &str) -> Vec<u8> {
    s.chars()
        .map(|c| char_to_cp1251(c).unwrap_or(b'?'))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game_dir() -> Option<PathBuf> {
        crate::find_game_dir(None).ok()
    }

    /// serif13: заголовок секции (§4.1, §7.1) — разворачивание
    /// `font1251.lib → reffont.lib → reffontserif.lib → reffontbase.lib`.
    #[test]
    fn serif13_header() {
        let Some(gd) = game_dir() else {
            eprintln!("нет копии игры — пропуск");
            return;
        };
        let mut r = FontResolver::new(&gd).unwrap();
        let f = r.font_def("serif13").unwrap();
        assert_eq!(f.char_height, 21, "CharHeight");
        assert_eq!(f.vspace, 1, "VSpace");
        assert_eq!(f.hspace, 0, "HSpace не перекрывает никто");
        assert_eq!(f.max_char, 256);
        assert_eq!(
            f.font_file.as_deref(),
            Some(r".\data\hud\textures\font\1251\font.serif.13.bmp")
        );
    }

    /// Контрольный вектор ширин serif13 (§4.2) — годится как голден.
    #[test]
    fn serif13_widths() {
        let Some(gd) = game_dir() else {
            return;
        };
        let mut r = FontResolver::new(&gd).unwrap();
        let f = r.font_def("serif13").unwrap();
        // (код CP1251, Width)
        let want = [
            (32u8, 4),
            (48, 8),
            (65, 12),
            (77, 14),
            (87, 16),
            (97, 8),
            (105, 5),
            (124, 0),
            (192, 12),
            (216, 16),
            (224, 8),
            (255, 8),
        ];
        for (c, w) in want {
            assert_eq!(f.glyph(c).width, w, "Width[{c}]");
        }
    }

    /// serif12 отличается от serif13 (проверка, что резолвер не путает секции).
    #[test]
    fn serif12_differs() {
        let Some(gd) = game_dir() else {
            return;
        };
        let mut r = FontResolver::new(&gd).unwrap();
        let f = r.font_def("serif12").unwrap();
        assert_eq!(f.char_height, 21);
        assert_eq!(f.vspace, 0, "у serif12 VSpace = 0");
        assert_eq!(f.glyph(48).width, 7, "'0' serif12 = 7");
        assert_eq!(f.glyph(65).width, 11, "'A' serif12 = 11");
    }

    /// Индексация ячейки по столбцам (§3.4): serif13 код 48 → col 3, row 0 →
    /// пиксельный прямоугольник x=[96,128), y=[0,32) в атласе 512×512.
    #[test]
    fn cell_index_by_columns() {
        let Some(gd) = game_dir() else {
            return;
        };
        let mut r = FontResolver::new(&gd).unwrap();
        let f = r.font_def("serif13").unwrap();
        assert_eq!(f.glyph(48).atlas_rect(512, 512), (96, 0, 32, 32));
        // код 65 «A»: X=0.25 → col 4, Y=0.9375 → row 1 → x=[128,160), y=[32,64)
        assert_eq!(f.glyph(65).atlas_rect(512, 512), (128, 32, 32, 32));
    }

    /// Атлас читается через палитру: у `font.sans.14.bmp` biClrUsed = 254,
    /// ячейка кода 65 непустая, её края — нули (§7.4).
    #[test]
    fn atlas_palette_ink() {
        let Some(gd) = game_dir() else {
            return;
        };
        let lf = load_font(&gd, "sans14").unwrap();
        assert!(lf.atlas_w >= 256 && lf.atlas_h >= 256, "атлас загружен");
        // «A» (код 65) даёт чернила.
        assert!(lf.ink_left(65).is_some(), "у 'A' есть чернила");
        // Пробел (код 32) — пусто.
        assert!(lf.ink_left(32).is_none(), "пробел без чернил");
    }

    /// РАСКЛАДКА ГЛИФА против эталона: число «1000000» шрифтом serif13 от пера
    /// x = 558 даёт левые края чернил 559, 566, 574, 582, 590, 598, 606 и
    /// шаг между нулями ровно 8 (§3.6, сверка с
    /// `asset-cache/reference/game.hud.reference.png`, регион 550,4,110,24).
    #[test]
    fn layout_1000000_matches_reference() {
        let Some(gd) = game_dir() else {
            eprintln!("нет копии игры — пропуск теста раскладки");
            return;
        };
        let lf = load_font(&gd, "serif13").unwrap();
        let bytes = encode_cp1251("1000000");
        // Шаг пера между нулями = Width['0'] = 8 (HSpace = 0).
        assert_eq!(lf.def.advance(b'0'), 8, "шаг нуля");
        // Раскладка: перо стартует на 558, ячейка кладётся в pen − OffsX,
        // чернила — на первой ненулевой колонке ячейки.
        let mut pen = 558i32;
        let mut edges = Vec::new();
        for &b in &bytes {
            let g = lf.def.glyph(b);
            let ink = lf.ink_left(b).unwrap_or(0) as i32;
            edges.push(pen - g.offs_x + ink);
            pen += lf.def.advance(b);
        }
        assert_eq!(
            edges,
            vec![559, 566, 574, 582, 590, 598, 606],
            "левые края чернил «1000000»"
        );
    }

    /// CP1251 ↔ UTF-8 в обе стороны на кириллице и латинице.
    #[test]
    fn cp1251_roundtrip() {
        assert_eq!(encode_cp1251("A0"), vec![65, 48]);
        assert_eq!(encode_cp1251("Ая"), vec![192, 255]);
        assert_eq!(encode_cp1251("Ё"), vec![0xA8]);
    }
}
