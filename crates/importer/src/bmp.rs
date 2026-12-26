//! Декодер BMP игры: атласы GUI (`data\hud\textures\ui\*.bmp`), картинки
//! узора земли и маска стыка блоков земли.
//!
//! Игра хранит их несжатыми: 24 bpp (без альфы), 32 bpp (BGRA) и 8 bpp с
//! палитрой (`data\terrain\tiles\textures\alpha.bmp`, атласы шрифтов).
//! Поддерживаем только BI_RGB — сжатых в данных игры нет.

use anyhow::{bail, ensure, Result};

/// Раскодированное изображение: RGBA8, построчно сверху вниз.
#[derive(Debug, Clone)]
pub struct BmpImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl BmpImage {
    /// Вырезка прямоугольника (в пикселях, начало — левый верхний угол).
    /// Выход за границы обрезается по краю атласа.
    pub fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> BmpImage {
        let x1 = x.min(self.width);
        let y1 = y.min(self.height);
        let x2 = (x + w).min(self.width);
        let y2 = (y + h).min(self.height);
        let (cw, ch) = (x2 - x1, y2 - y1);
        let mut rgba = Vec::with_capacity((cw * ch * 4) as usize);
        for row in y1..y2 {
            let start = ((row * self.width + x1) * 4) as usize;
            rgba.extend_from_slice(&self.rgba[start..start + (cw * 4) as usize]);
        }
        BmpImage {
            width: cw,
            height: ch,
            rgba,
        }
    }
}

fn u16le(b: &[u8], off: usize) -> u32 {
    u16::from_le_bytes([b[off], b[off + 1]]) as u32
}

fn u32le(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

/// Размер BMP по одному заголовку, без раскодирования пикселей: атласов 24,
/// а самый крупный весит 16 МБ в RGBA — читать их целиком ради ширины дорого.
pub fn read_size(path: &std::path::Path) -> Option<(u32, u32)> {
    use std::io::Read;
    let mut head = [0u8; 54];
    std::fs::File::open(path).ok()?.read_exact(&mut head).ok()?;
    if &head[0..2] != b"BM" {
        return None;
    }
    let w = u32le(&head, 18);
    let h = u32le(&head, 22) as i32;
    Some((w, h.unsigned_abs()))
}

/// Палитра BMP: BGRA-четвёрки сразу за заголовком (`14 + biSize`), выход —
/// RGB. `biClrUsed = 0` значит полную палитру в 256 записей; у картинок игры
/// он бывает меньше (`alpha.bmp` — 254, атласы шрифтов — 17).
fn read_palette(bytes: &[u8]) -> Result<[[u8; 3]; 256]> {
    let hdr = u32le(bytes, 14) as usize;
    let clr_used = u32le(bytes, 46);
    let n = if clr_used == 0 {
        256
    } else {
        clr_used.min(256)
    } as usize;
    let off = 14 + hdr;
    ensure!(bytes.len() >= off + n * 4, "BMP: палитра обрезана");
    let mut pal = [[0u8; 3]; 256];
    for (i, e) in pal.iter_mut().take(n).enumerate() {
        let s = off + i * 4;
        *e = [bytes[s + 2], bytes[s + 1], bytes[s]];
    }
    Ok(pal)
}

/// Разбор BMP из байтов. 8 (палитра) / 24 / 32 bpp BI_RGB, снизу-вверх
/// (обычный BMP) или сверху-вниз (отрицательная высота).
///
/// У 8 bpp цвет берётся ИЗ ПАЛИТРЫ, а не из индекса: у картинок игры они не
/// совпадают. Замер `alpha.bmp` (`biClrUsed = 254`): палитра серая (R = G = B
/// во всех 254 записях), неубывающая, записи 0..3 — нули, запись 253 = 255, а
/// индексу не равны 202 записи из 254 — смещение «значение − индекс» гуляет от
/// −3 до +2.
pub fn decode_bmp(bytes: &[u8]) -> Result<BmpImage> {
    ensure!(bytes.len() >= 54, "BMP короче заголовка: {}", bytes.len());
    ensure!(&bytes[0..2] == b"BM", "не BMP (нет сигнатуры BM)");
    let data_off = u32le(bytes, 10) as usize;
    let hdr = u32le(bytes, 14);
    ensure!(
        hdr >= 40,
        "BMP: заголовок {hdr} байт (BITMAPCOREHEADER) не поддержан"
    );
    let width = u32le(bytes, 18) as i32;
    let raw_height = u32le(bytes, 22) as i32;
    let bpp = u16le(bytes, 28);
    let compression = u32le(bytes, 30);
    ensure!(
        compression == 0,
        "BMP: поддержан только BI_RGB, тут {compression}"
    );
    if bpp != 8 && bpp != 24 && bpp != 32 {
        bail!("BMP: поддержаны 8/24/32 bpp, тут {bpp}");
    }
    let pal = if bpp == 8 {
        Some(read_palette(bytes)?)
    } else {
        None
    };
    let top_down = raw_height < 0;
    let height = raw_height.unsigned_abs();
    let width = u32::try_from(width)?;
    let row_bytes = (width * bpp / 8).div_ceil(4) * 4;
    let need = data_off + (row_bytes * height) as usize;
    ensure!(bytes.len() >= need, "BMP обрезан: {} < {need}", bytes.len());

    let mut rgba = vec![0u8; (width * height * 4) as usize];
    let mut any_alpha = false;
    for out_row in 0..height {
        let src_row = if top_down {
            out_row
        } else {
            height - 1 - out_row
        };
        let src = data_off + (src_row * row_bytes) as usize;
        for x in 0..width {
            let s = src + (x * bpp / 8) as usize;
            let d = ((out_row * width + x) * 4) as usize;
            if let Some(pal) = &pal {
                let c = pal[bytes[s] as usize];
                rgba[d..d + 3].copy_from_slice(&c);
                rgba[d + 3] = 255;
                continue;
            }
            rgba[d] = bytes[s + 2];
            rgba[d + 1] = bytes[s + 1];
            rgba[d + 2] = bytes[s];
            if bpp == 32 {
                rgba[d + 3] = bytes[s + 3];
                any_alpha |= bytes[s + 3] != 0;
            } else {
                rgba[d + 3] = 255;
            }
        }
    }
    // Частый артефакт экспорта: 32 bpp с нулевой альфой по всему полю.
    if bpp == 32 && !any_alpha {
        for px in rgba.chunks_exact_mut(4) {
            px[3] = 255;
        }
    }
    Ok(BmpImage {
        width,
        height,
        rgba,
    })
}

/// 8-битный палитровый BMP → карта альфы (яркость палитры), построчно
/// сверху вниз. Атласы шрифтов (`data\hud\textures\font\**`) хранятся так:
/// палитра всегда серая (R=G=B), альфа = яркость (`imagealpha =
/// tiaAlphaFromIntensity`, `docs/spec/fonts.md` §3.5). Индекс ≠ яркость —
/// палитру читать обязательно (у части файлов `biClrUsed` = 254/17).
#[derive(Debug, Clone)]
pub struct AlphaImage {
    pub width: u32,
    pub height: u32,
    /// Один байт на пиксель — альфа.
    pub alpha: Vec<u8>,
}

/// Разбор 8-битного BMP в карту альфы. Хвост сверх `bfOffBits + W·H`
/// (у атласов шрифтов — 2 нулевых байта) игнорируется.
pub fn decode_bmp8_alpha(bytes: &[u8]) -> Result<AlphaImage> {
    ensure!(bytes.len() >= 54, "BMP короче заголовка: {}", bytes.len());
    ensure!(&bytes[0..2] == b"BM", "не BMP (нет сигнатуры BM)");
    let data_off = u32le(bytes, 10) as usize;
    let width = u32le(bytes, 18);
    let raw_height = u32le(bytes, 22) as i32;
    let bpp = u16le(bytes, 28);
    let compression = u32le(bytes, 30);
    ensure!(
        compression == 0,
        "BMP: поддержан только BI_RGB, тут {compression}"
    );
    ensure!(bpp == 8, "decode_bmp8_alpha ждёт 8 bpp, тут {bpp}");
    ensure!(
        u32le(bytes, 14) >= 40,
        "BMP: заголовок короче BITMAPINFOHEADER"
    );
    // Палитра серая (R = G = B) и у шрифтов, и у маски стыка земли, поэтому
    // яркость — это канал R.
    let pal = read_palette(bytes)?.map(|c| c[0]);
    let top_down = raw_height < 0;
    let height = raw_height.unsigned_abs();
    let row_bytes = width.div_ceil(4) * 4;
    let need = data_off + (row_bytes * height) as usize;
    ensure!(bytes.len() >= need, "BMP обрезан: {} < {need}", bytes.len());
    let mut alpha = vec![0u8; (width * height) as usize];
    for out_row in 0..height {
        let src_row = if top_down {
            out_row
        } else {
            height - 1 - out_row
        };
        let src = data_off + (src_row * row_bytes) as usize;
        for x in 0..width {
            let idx = bytes[src + x as usize] as usize;
            alpha[(out_row * width + x) as usize] = pal[idx];
        }
    }
    Ok(AlphaImage {
        width,
        height,
        alpha,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Собранный вручную BMP 2×2, 24 bpp: верхний ряд красный+зелёный,
    /// нижний синий+белый (в файле — снизу вверх).
    fn tiny_bmp() -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(b"BM");
        b.extend_from_slice(&70u32.to_le_bytes()); // размер файла
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(&54u32.to_le_bytes()); // смещение данных
        b.extend_from_slice(&40u32.to_le_bytes()); // BITMAPINFOHEADER
        b.extend_from_slice(&2i32.to_le_bytes()); // ширина
        b.extend_from_slice(&2i32.to_le_bytes()); // высота (снизу вверх)
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&24u16.to_le_bytes());
        b.extend_from_slice(&[0; 24]); // compression..colors
                                       // нижний ряд: синий (BGR: FF 00 00), белый; паддинг до 8 байт
        b.extend_from_slice(&[0xFF, 0, 0, 0xFF, 0xFF, 0xFF, 0, 0]);
        // верхний ряд: красный (0 0 FF), зелёный (0 FF 0)
        b.extend_from_slice(&[0, 0, 0xFF, 0, 0xFF, 0, 0, 0]);
        b
    }

    #[test]
    fn decode_and_crop() {
        let img = decode_bmp(&tiny_bmp()).unwrap();
        assert_eq!((img.width, img.height), (2, 2));
        // верхний левый — красный, верхний правый — зелёный
        assert_eq!(&img.rgba[0..4], &[0xFF, 0, 0, 0xFF]);
        assert_eq!(&img.rgba[4..8], &[0, 0xFF, 0, 0xFF]);
        // нижний левый — синий
        assert_eq!(&img.rgba[8..12], &[0, 0, 0xFF, 0xFF]);
        let c = img.crop(1, 0, 1, 1);
        assert_eq!((c.width, c.height), (1, 1));
        assert_eq!(&c.rgba[..], &[0, 0xFF, 0, 0xFF]);
    }

    #[test]
    fn rejects_garbage() {
        assert!(decode_bmp(b"nope").is_err());
    }

    /// Собранный вручную BMP 2×2, 8 bpp: палитра ЦВЕТНАЯ и непрямая, так
    /// что подмена «индекс вместо цвета» видна сразу.
    fn tiny_bmp8() -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(b"BM");
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(&(54u32 + 3 * 4).to_le_bytes()); // данные за палитрой
        b.extend_from_slice(&40u32.to_le_bytes()); // BITMAPINFOHEADER
        b.extend_from_slice(&2i32.to_le_bytes()); // ширина
        b.extend_from_slice(&2i32.to_le_bytes()); // высота (снизу вверх)
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&8u16.to_le_bytes()); // 8 bpp
        b.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&[0; 8]);
        b.extend_from_slice(&3u32.to_le_bytes()); // biClrUsed = 3
        b.extend_from_slice(&0u32.to_le_bytes());
        // палитра BGRA: [0] чёрный, [1] красный, [2] зелёный
        b.extend_from_slice(&[0, 0, 0, 0]);
        b.extend_from_slice(&[0, 0, 0xFF, 0]);
        b.extend_from_slice(&[0, 0xFF, 0, 0]);
        b.extend_from_slice(&[1, 2, 0, 0]); // нижний ряд
        b.extend_from_slice(&[2, 0, 0, 0]); // верхний ряд
        b
    }

    /// 8 bpp: цвет берётся из палитры, альфа непрозрачная. Без этого
    /// `alpha.bmp` земли не разбирался вовсе (кирпич N-K130).
    #[test]
    fn decode_8bpp_takes_color_from_palette() {
        let img = decode_bmp(&tiny_bmp8()).unwrap();
        assert_eq!((img.width, img.height), (2, 2));
        // верхний ряд: индексы 2, 0 → зелёный, чёрный
        assert_eq!(&img.rgba[0..4], &[0, 0xFF, 0, 0xFF]);
        assert_eq!(&img.rgba[4..8], &[0, 0, 0, 0xFF]);
        // нижний ряд: индексы 1, 2 → красный, зелёный
        assert_eq!(&img.rgba[8..12], &[0xFF, 0, 0, 0xFF]);
        assert_eq!(&img.rgba[12..16], &[0, 0xFF, 0, 0xFF]);
    }

    /// Старый 12-байтовый заголовок (`alphanull.bmp` игры) отвергается
    /// внятно, а не читается как мусор с чужих смещений.
    #[test]
    fn rejects_core_header() {
        let mut b = tiny_bmp8();
        b[14] = 12;
        let e = decode_bmp(&b).unwrap_err().to_string();
        assert!(e.contains("BITMAPCOREHEADER"), "{e}");
    }

    /// 8-битный BMP 2×2 с непрямой палитрой: индекс 1 → яркость 200,
    /// индекс 2 → 100. Проверяем, что альфа берётся ЧЕРЕЗ палитру.
    #[test]
    fn decode8_reads_palette_not_index() {
        let mut b = Vec::new();
        b.extend_from_slice(b"BM");
        b.extend_from_slice(&0u32.to_le_bytes()); // размер файла (не читаем)
        b.extend_from_slice(&[0; 4]);
        let data_off = 54u32 + 3 * 4; // 3 записи палитры
        b.extend_from_slice(&data_off.to_le_bytes());
        b.extend_from_slice(&40u32.to_le_bytes()); // BITMAPINFOHEADER
        b.extend_from_slice(&2i32.to_le_bytes()); // ширина
        b.extend_from_slice(&2i32.to_le_bytes()); // высота (снизу вверх)
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&8u16.to_le_bytes()); // 8 bpp
        b.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        b.extend_from_slice(&0u32.to_le_bytes()); // размер картинки
        b.extend_from_slice(&[0; 8]); // разрешение
        b.extend_from_slice(&3u32.to_le_bytes()); // biClrUsed = 3
        b.extend_from_slice(&0u32.to_le_bytes());
        // палитра BGRA: [0]=0, [1]=200, [2]=100
        b.extend_from_slice(&[0, 0, 0, 0]);
        b.extend_from_slice(&[200, 200, 200, 0]);
        b.extend_from_slice(&[100, 100, 100, 0]);
        // нижний ряд (в файле первый): индексы 1, 2; паддинг до 4 байт
        b.extend_from_slice(&[1, 2, 0, 0]);
        // верхний ряд: индексы 0, 1
        b.extend_from_slice(&[0, 1, 0, 0]);
        let img = decode_bmp8_alpha(&b).unwrap();
        assert_eq!((img.width, img.height), (2, 2));
        // верхний ряд (top-down): 0 → 0, 1 → 200
        assert_eq!(&img.alpha[0..2], &[0, 200]);
        // нижний ряд: 1 → 200, 2 → 100
        assert_eq!(&img.alpha[2..4], &[200, 100]);
    }
}
