//! Маски местности `data/gen/terrainmasks*/<тип>/<N>pl_*.tga` — стартовые
//! точки карты.
//!
//! Точки в оригинале не вычисляются, а НАРИСОВАНЫ: генератор сканирует битмап
//! и считает стартовой точкой каждый пиксель (255,255,255)
//! (generatemap.inc:325, 413). Спека — `docs/spec/start-layout.md` §3.2.
//!
//! Файлы игры — TGA 320×320, 24 bpp, RLE (тип 10), начало данных в левом
//! НИЖНЕМ углу (бит 5 дескриптора = 0). Здесь поддержаны типы 2 (без сжатия)
//! и 10 (RLE) при 24/32 bpp — всё, что встречается в поставке.
//!
//! Сами маски — ассет GSC: в git не идут, разобранный результат кладётся в
//! `asset-cache/` (решение владельца 2026-08-08).

use anyhow::{bail, Result};
use data::starting::{MaskPoints, StartPointsDb};
use data::terrainwater::{TerrainWaterDb, WaterMask};
use std::path::Path;

/// Распакованный битмап, строки СВЕРХУ ВНИЗ (как их видит движок).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// RGB по строкам, `rgb[y * width + x]`.
    pub rgb: Vec<[u8; 3]>,
}

impl Image {
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 3] {
        self.rgb[(y * self.width + x) as usize]
    }
}

/// Разбор TGA. Поддержаны true-color 24/32 bpp, с RLE и без.
pub fn decode(bytes: &[u8]) -> Result<Image> {
    if bytes.len() < 18 {
        bail!("TGA короче заголовка ({} байт)", bytes.len());
    }
    let idlen = bytes[0] as usize;
    let colormap = bytes[1];
    let imgtype = bytes[2];
    let width = u32::from(u16::from_le_bytes([bytes[12], bytes[13]]));
    let height = u32::from(u16::from_le_bytes([bytes[14], bytes[15]]));
    let bpp = bytes[16];
    let descriptor = bytes[17];
    if colormap != 0 {
        bail!("TGA с палитрой не поддержан");
    }
    if imgtype != 2 && imgtype != 10 {
        bail!("тип TGA {imgtype} не поддержан (нужен 2 или 10)");
    }
    if bpp != 24 && bpp != 32 {
        bail!("{bpp} бит на пиксель не поддержаны");
    }
    if width == 0 || height == 0 {
        bail!("нулевой размер TGA");
    }
    let bypp = (bpp / 8) as usize;
    let mut data = &bytes[18 + idlen..];
    let total = (width * height) as usize;
    // BGR(A) в порядке файла.
    let mut raw: Vec<[u8; 3]> = Vec::with_capacity(total);
    if imgtype == 2 {
        if data.len() < total * bypp {
            bail!("TGA обрывается: нужно {} байт", total * bypp);
        }
        for i in 0..total {
            let p = &data[i * bypp..];
            raw.push([p[2], p[1], p[0]]);
        }
    } else {
        while raw.len() < total {
            let Some((&header, rest)) = data.split_first() else {
                bail!("RLE обрывается на {} пикселях из {total}", raw.len());
            };
            let count = usize::from(header & 0x7f) + 1;
            data = rest;
            if header & 0x80 != 0 {
                if data.len() < bypp {
                    bail!("RLE-пакет обрывается");
                }
                let px = [data[2], data[1], data[0]];
                for _ in 0..count {
                    raw.push(px);
                }
                data = &data[bypp..];
            } else {
                if data.len() < count * bypp {
                    bail!("raw-пакет обрывается");
                }
                for k in 0..count {
                    let p = &data[k * bypp..];
                    raw.push([p[2], p[1], p[0]]);
                }
                data = &data[count * bypp..];
            }
        }
        raw.truncate(total);
    }
    // Бит 5 дескриптора: 0 — данные идут снизу вверх, 1 — сверху вниз.
    let top_down = descriptor & 0x20 != 0;
    let rgb = if top_down {
        raw
    } else {
        let mut flipped = Vec::with_capacity(total);
        for y in (0..height).rev() {
            let row = (y * width) as usize;
            flipped.extend_from_slice(&raw[row..row + width as usize]);
        }
        flipped
    };
    Ok(Image { width, height, rgb })
}

/// Стартовые точки битмапа: белые пиксели в порядке скана (строки сверху
/// вниз, внутри строки слева направо) — тот же порядок, что у
/// generatemap.inc:397-436. Повторы координат отбрасываются (`:417-435`),
/// потолок — `gc_MaxPlayerCount = 12` (`:415`).
pub fn start_points(img: &Image) -> Vec<[u32; 2]> {
    let mut out: Vec<[u32; 2]> = Vec::new();
    for y in 0..img.height {
        for x in 0..img.width {
            if img.pixel(x, y) != [255, 255, 255] {
                continue;
            }
            if out.len() >= 12 {
                return out;
            }
            if !out.contains(&[x, y]) {
                out.push([x, y]);
            }
        }
    }
    out
}

/// Число игроков из имени файла (`4pl_mask_nowater_170_gauss.tga` → 4);
/// имя без префикса `<N>pl` даёт 0 — такие файлы генератор не выбирает
/// (generatemap.inc:181).
fn players_of(name: &str) -> u8 {
    let digits: String = name.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !name[digits.len()..].starts_with("pl") {
        return 0;
    }
    digits.parse().unwrap_or(0)
}

/// Синий канал битмапа с ЗАНУЛЁННЫМИ белыми пикселями и число пикселей с
/// ненулевым красным каналом среди оставшихся.
///
/// Зануление — не наша вольность: оригинал, найдя стартовую точку, тут же
/// пишет `fr := 0; fg := 0; fb := 0` (generatemap.inc:440-442), и дальше вся
/// генерация видит там чёрный пиксель. Без этого белая точка (B = 255) стала
/// бы самым глубоким местом карты, а игрок начинал бы на дне.
fn water_plane(img: &Image) -> (Vec<u8>, u32) {
    let mut blue = Vec::with_capacity((img.width * img.height) as usize);
    let mut red = 0u32;
    for y in 0..img.height {
        for x in 0..img.width {
            let p = img.pixel(x, y);
            if p == [255, 255, 255] {
                blue.push(0);
                continue;
            }
            if p[0] != 0 {
                red += 1;
            }
            blue.push(p[2]);
        }
    }
    (blue, red)
}

/// Обход папки масок Steam-копии. `roots` — подпапки `data/gen`, которые
/// нужно просмотреть (`terrainmasks.dlc5` при `gRecordGeneratorVersion >= 91`,
/// dogenerate.inc:1547-1561).
///
/// Возвращает ОБА кэша сразу — стартовые точки и водные плоскости: файлов
/// 1856, и декодировать их дважды незачем.
pub fn read(game_dir: &Path, roots: &[&str]) -> Result<(StartPointsDb, TerrainWaterDb)> {
    let mut db = StartPointsDb::default();
    let mut water = TerrainWaterDb::default();
    for root in roots {
        let dir = game_dir.join("data").join("gen").join(root);
        let Ok(types) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut types: Vec<_> = types.flatten().map(|e| e.path()).collect();
        types.sort();
        for terrain_dir in types.iter().filter(|p| p.is_dir()) {
            let terrain = terrain_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_string();
            let Ok(files) = std::fs::read_dir(terrain_dir) else {
                continue;
            };
            let mut files: Vec<_> = files.flatten().map(|e| e.path()).collect();
            files.sort();
            for path in files {
                let name = match path.file_name().and_then(|s| s.to_str()) {
                    Some(n) if n.to_ascii_lowercase().ends_with(".tga") => n.to_string(),
                    _ => continue,
                };
                let players = players_of(&name);
                if players == 0 {
                    continue;
                }
                let bytes = std::fs::read(&path)?;
                let img = decode(&bytes).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
                let (blue, red) = water_plane(&img);
                water.masks.push(WaterMask::pack(
                    root, &terrain, &name, img.width, img.height, &blue, red,
                )?);
                db.masks.push(MaskPoints {
                    root: (*root).to_string(),
                    terrain: terrain.clone(),
                    file: name,
                    players,
                    width: img.width,
                    height: img.height,
                    points: start_points(&img),
                });
            }
        }
    }
    Ok((db, water))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Синтетический TGA 4×2 без сжатия, снизу вверх: белый пиксель в
    /// левом нижнем углу файла = ЛЕВЫЙ ВЕРХНИЙ после переворота? Нет:
    /// первая строка файла — нижняя строка картинки.
    fn raw_tga(top_down: bool) -> Vec<u8> {
        let mut v = vec![0u8; 18];
        v[2] = 2; // без сжатия
        v[12] = 4; // width = 4
        v[14] = 2; // height = 2
        v[16] = 24;
        v[17] = if top_down { 0x20 } else { 0 };
        // строка 0 файла: белый в x=1
        for x in 0..4 {
            let c: [u8; 3] = if x == 1 { [255, 255, 255] } else { [0, 0, 0] };
            v.extend_from_slice(&[c[2], c[1], c[0]]);
        }
        // строка 1 файла: белый в x=3
        for x in 0..4 {
            let c: [u8; 3] = if x == 3 { [255, 255, 255] } else { [0, 0, 0] };
            v.extend_from_slice(&[c[2], c[1], c[0]]);
        }
        v
    }

    #[test]
    fn bottom_up_rows_are_flipped() {
        let img = decode(&raw_tga(false)).expect("разбор");
        assert_eq!((img.width, img.height), (4, 2));
        // Нижняя строка файла идёт первой → в картинке она нижняя (y=1).
        assert_eq!(start_points(&img), vec![[3, 0], [1, 1]]);
        let img = decode(&raw_tga(true)).expect("разбор");
        assert_eq!(start_points(&img), vec![[1, 0], [3, 1]]);
    }

    /// RLE: один пакет-повтор (2 чёрных) и один raw-пакет (2 пикселя).
    #[test]
    fn rle_packets() {
        let mut v = vec![0u8; 18];
        v[2] = 10;
        v[12] = 4;
        v[14] = 1;
        v[16] = 24;
        v[17] = 0x20;
        v.push(0x81); // повтор ×2
        v.extend_from_slice(&[0, 0, 0]);
        v.push(0x01); // raw ×2
        v.extend_from_slice(&[255, 255, 255]);
        v.extend_from_slice(&[0, 0, 0]);
        let img = decode(&v).expect("разбор");
        assert_eq!(img.width * img.height, 4);
        assert_eq!(start_points(&img), vec![[2, 0]]);
    }

    #[test]
    fn player_count_from_name() {
        assert_eq!(players_of("4pl_mask_nowater_170_gauss.tga"), 4);
        assert_eq!(players_of("12pl_x.tga"), 12);
        assert_eq!(players_of("mask.tga"), 0);
    }
}
