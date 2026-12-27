//! Битовая маска полуклеток: один бит на клетку под заданный предикат тега.
//!
//! Зачем. `Map::tag` — это проверка границ, счётчик стен, счётчик зданий и
//! слой рельефа: четыре массива и ветвление на каждый вопрос. Обходы, которые
//! спрашивают соседей (Дейкстра поля потока, заливка регионов), задают этот
//! вопрос по восемь-девять раз на клетку — около тринадцати миллионов раз на
//! полное поле карты 640×640. Маска отвечает одним битом, целиком (51 КБ)
//! влезает в L2 и строится ОДИН раз на изменение проходимости — по одному
//! вызову `tag` на клетку.
//!
//! Маска — производное карты, в состояние мира не входит и на результат не
//! влияет: значения побитово те же, что у исходного предиката.

use crate::map::{Layer, Map};

/// Маска «клетка удовлетворяет предикату» по полуклеткам карты.
#[derive(Clone, Debug, Default)]
pub(crate) struct CellMask {
    w: i32,
    h: i32,
    /// Бит на полуклетку, row-major: 1 — предикат истинен.
    bits: Vec<u64>,
}

impl CellMask {
    #[cfg(test)]
    pub(crate) fn empty_area(w: i32, h: i32) -> Self {
        Self {
            w,
            h,
            bits: vec![0; (w as usize * h as usize).div_ceil(64)],
        }
    }

    /// Ширина карты в полуклетках на момент построения.
    pub(crate) fn width(&self) -> i32 {
        self.w
    }

    /// Высота карты в полуклетках на момент построения.
    pub(crate) fn height(&self) -> i32 {
        self.h
    }

    /// Построена ли (после [`CellMask::forget`] — нет).
    pub(crate) fn is_empty(&self) -> bool {
        self.bits.is_empty()
    }

    /// Забыть содержимое: следующий `rebuild` обязателен.
    pub(crate) fn forget(&mut self) {
        self.bits.clear();
    }

    /// Пересчитать под карту: один `tag` на полуклетку.
    pub(crate) fn rebuild(&mut self, map: &Map, pred: fn(u8) -> bool) {
        let (w, h) = (map.half_width(), map.half_height());
        self.w = w;
        self.h = h;
        self.bits.clear();
        self.bits.resize((w as usize * h as usize).div_ceil(64), 0);
        let mut i = 0usize;
        for hz in 0..h {
            for hx in 0..w {
                if pred(map.tag(hx, hz, Layer::Units)) {
                    self.bits[i >> 6] |= 1u64 << (i & 63);
                }
                i += 1;
            }
        }
    }

    /// Точечно переписать бит клетки: проходимость сменилась в нескольких
    /// полуклетках (футпринт здания), а `rebuild` — проход по ВСЕЙ карте.
    /// Вне карты и до `rebuild` — ничего не делает.
    pub(crate) fn set(&mut self, x: i32, y: i32, v: bool) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h || self.bits.is_empty() {
            return;
        }
        let i = x as usize + y as usize * self.w as usize;
        if v {
            self.bits[i >> 6] |= 1u64 << (i & 63);
        } else {
            self.bits[i >> 6] &= !(1u64 << (i & 63));
        }
    }

    /// Истинен ли предикат в клетке. Вне карты — `false` (у `Map::tag` вне
    /// карты `TAG_TERRAIN`, а он не проходим ни для суши, ни для воды).
    #[inline(always)]
    pub(crate) fn get(&self, x: i32, y: i32) -> bool {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return false;
        }
        let i = x as usize + y as usize * self.w as usize;
        self.bits[i >> 6] & (1u64 << (i & 63)) != 0
    }
}
