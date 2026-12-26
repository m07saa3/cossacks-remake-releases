//! Маска местности (`gMapMask`) — вход генерации, а не состояние мира: класс
//! рельефа по красному каналу и синий канал, из которого выводятся высоты.

use super::*;

/// Класс рельефа пикселя маски — `case ir of` по красному каналу
/// (generatemap.inc:454-472): 255/191 плато, 96/112 холм, 48/88 овраг,
/// остальное — ничего.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MaskTerrain {
    /// `cRNone` (generatemap.inc:11).
    #[default]
    None,
    /// `cRPlateau`.
    Plateau,
    /// `cRHill`.
    Hill,
    /// `cRRavine`.
    Ravine,
}

impl MaskTerrain {
    /// Класс по байту красного канала (generatemap.inc:20-27, 455-472):
    /// `cRColorPlateau = 255`, `cRColorPlateauSmooth = 191`,
    /// `cRColorHill = 96`, `cRColorHillSmooth = 112`, `cRColorRavine = 48`,
    /// `cRColorRavineSmooth = 88`.
    pub fn of_red(r: u8) -> Self {
        match r {
            255 | 191 => MaskTerrain::Plateau,
            96 | 112 => MaskTerrain::Hill,
            48 | 88 => MaskTerrain::Ravine,
            _ => MaskTerrain::None,
        }
    }
}

/// Высота вершины из пикселя маски (generatemap.inc:567-574):
///
/// ```text
/// hwater   = cWaterHeight * (fb * (1 + fr*3.5))     // cWaterHeight = -1.1
/// hterrain = cPlateauHeight*fr | cHillHeight*fr | cRavineHeight*fr | 0
/// h        = hwater + hterrain
/// ```
///
/// `fr`, `fb` — красный и синий каналы в 0..1, у нас байты 0..255.
///
/// В МАСКАХ ПОСТАВКИ красный канал пуст у всех файлов (замер 34 файлов из
/// 11 папок `terrainmasks.dlc5`, `docs/spec/mapgen-resources.md` §3.2),
/// поэтому в живой игре формула вырождается в `h = -1.1 * b/255`. Полная
/// форма перенесена всё равно: она понадобится редакторским маскам и
/// проверяется тестом.
pub fn height_from_mask(r: u8, b: u8, terrain: MaskTerrain) -> Fx {
    let fr = Fx::from_num(r) / 255;
    let fb = Fx::from_num(b) / 255;
    // 3.5 = 7/2 точной дробью.
    let hwater = mask_water_height() * (fb * (Fx::ONE + fr * 7 / 2));
    let hterrain = match terrain {
        MaskTerrain::None => Fx::ZERO,
        MaskTerrain::Plateau => plateau_height() * fr,
        MaskTerrain::Hill => hill_height() * fr,
        MaskTerrain::Ravine => ravine_height() * fr,
    };
    hwater + hterrain
}

/// Синий канал маски местности — то, из чего генератор выводит высоты и воду.
///
/// **Это НЕ состояние мира**, а вход генерации: маска живёт ровно столько,
/// сколько строится [`Map`], и в снапшот не попадает (в снапшоте — её
/// результат: высоты, теги и водные поля). Ядро файлов не читает: байты
/// приносит вызывающий (`spec-extractor --startpoints` кладёт их в
/// `asset-cache/terrainwater.bin`, `docs/spec/mapgen-resources.md` §3.2).
///
/// Красного канала здесь нет намеренно — см. [`height_from_mask`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeightMask {
    width: u32,
    height: u32,
    blue: Vec<u8>,
}

impl HeightMask {
    /// `blue` — канал B по строкам СВЕРХУ ВНИЗ, длиной `width*height`.
    /// Пиксели стартовых точек в маске белые, и оригинал зануляет им цвет
    /// сразу после скана (`fr := 0; fg := 0; fb := 0`,
    /// generatemap.inc:440-442) — то же обязан сделать поставщик байтов,
    /// иначе стартовая точка окажется на дне.
    pub fn new(width: u32, height: u32, blue: Vec<u8>) -> Self {
        assert_eq!(
            blue.len(),
            (width as usize) * (height as usize),
            "маска местности не того размера"
        );
        HeightMask {
            width,
            height,
            blue,
        }
    }

    /// Сухая карта: маска без единого водного пикселя («Суша», `nowater2`).
    pub fn flat(width: u32, height: u32) -> Self {
        HeightMask::new(width, height, vec![0; (width * height) as usize])
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn is_empty(&self) -> bool {
        self.blue.is_empty()
    }

    /// Синий канал КЛЕТКИ карты `(x, y)`.
    ///
    /// Две ступени оригинала: сначала `gMapMask[x,y]` набирается из битмапа
    /// пересчётом `bitmapx = floor((x/mapwidth)*srcwidth)`
    /// (generatemap.inc:402-410, повтор :541-542), потом читатели высот и
    /// коллизии клампят индекс в карту — `ix = ClampInt(x, 0, mapwidth-1)`
    /// (generatemap.inc:562-563, texturemap.inc:59-60). Обе ступени здесь.
    ///
    /// Деление целочисленное: `floor(x*srcW/mapW)` — точный пол той же дроби,
    /// float в ядре запрещён.
    pub fn blue_for_cell(&self, x: i32, y: i32, map_w: u32, map_h: u32) -> u8 {
        if self.blue.is_empty() || map_w == 0 || map_h == 0 {
            return 0;
        }
        let ix = x.clamp(0, map_w as i32 - 1) as i64;
        let iy = y.clamp(0, map_h as i32 - 1) as i64;
        let bx = (ix * self.width as i64 / map_w as i64).clamp(0, self.width as i64 - 1);
        let by = (iy * self.height as i64 / map_h as i64).clamp(0, self.height as i64 - 1);
        self.blue[(by * self.width as i64 + bx) as usize]
    }

    /// Глубокая вода в клетке: `gMapMask[x,y].water = cBWater` — это РОВНО
    /// `B = 255` (`case ib of cBColorWater`, generatemap.inc:486-490), а не
    /// «B > 0». Именно по ней ищется вода в радиусе 2 при сглаживании
    /// (generatemap.inc:621-634).
    pub fn is_deep_water(&self, x: i32, y: i32, map_w: u32, map_h: u32) -> bool {
        self.blue_for_cell(x, y, map_w, map_h) == 255
    }
}
