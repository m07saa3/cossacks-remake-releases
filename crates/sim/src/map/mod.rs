//! Карта: полутайловая решётка коллизий, теги проходимости и высоты.
//! Часть состояния мира — сериализуется и хэшируется.
//!
//! # Решётка
//!
//! Тайл — мировая единица 1×1. Решётка КОЛЛИЗИЙ вдвое подробнее:
//! `gc_collision_size = 0.5` (dmscript.global:178),
//! `gc_MaxColMapWidth = 2*gc_MaxMapWidth` (dmscript.global:132-135) — то есть
//! `2W × 2H` ПОЛУКЛЕТОК. Полуклетка `k` покрывает отрезок `[k/2, (k+1)/2)`,
//! её центр — `k/2 + 0.25`.
//!
//! Адресация оригинала (misc.script:5165-5174): `i = floor(2*x + W)`, обратно
//! `x = (i - W)/2`. Слагаемое `W` там потому, что начало координат карты —
//! её ЦЕНТР (диапазон `[-W/2, W/2)`, misc.script:66-72); у нас начало в углу
//! и диапазон `[0, W)`, поэтому сдвиг уже применён и формула сводится к
//! `i = floor(2*x)`. Проверка из спеки (`docs/spec/terrain.md` §3.1): при
//! `W = 320` оригинальная точка `x = -160` (наша `0`) даёт `0`, а `x = 159.5`
//! (наша `319.5`) — `639`.
//!
//! Пространственная решётка юнитов ([`crate::grid`]) остаётся ТАЙЛОВОЙ: она
//! derived-данные для поиска соседей, к проходимости отношения не имеет.
//! На полуклетки переехали только коллизия и занятость зданиями.
//!
//! # Два слоя и девять тегов
//!
//! `GetMapCollisionTag(x, z, bBuildings)` (dmscript.global:84-92) читает один
//! из двух слоёв: `false` — слой ЮНИТОВ (по нему ходят), `true` — слой
//! ЗДАНИЙ (по нему проверяется место под постройку, misc.script:4973).
//! Слои не копия друг друга, и разница выводится из вызовов записи:
//!
//! * рельеф и вода пишутся `MapDrawCollision(..., 1, True)` — в ОБА слоя
//!   (texturemap.inc:83-128): на крутом склоне и в воде нельзя ни ходить, ни
//!   строить;
//! * заливка карманов (`..., 0, False`, texturemap.inc:150, 172) и полоса
//!   берега 109/110 (`..., 0, false`, misc.script:5203-5205) пишутся ТОЛЬКО
//!   в слой юнитов. Отсюда и смысл: у самой воды не пройти, но порт
//!   поставить можно;
//! * футпринт здания движок пишет сам: `Priority = 80 =
//!   gc_collisiontag_building` (ref/refbuilding.prop:43) и `Options { coTest =
//!   True, coWrite = True }` (ref/refbuilding.prop:60-63); соседний блок
//!   `ChildrenOptions` (:64-67) — про ДЕТЕЙ объекта, там оба флага `False`.
//!   Снимается запись вызовом `_unit_SetTerrainCollision(myHnd,
//!   gc_collisiontag_none)` → `MapDrawCollision(.., 0, false)`
//!   (unit.script:12258).
//!
//! Занятость зданиями хранится отдельным СЧЁТЧИКОМ на полуклетку, а не тегом:
//! снос обязан вернуть клетке её исходный тег рельефа, а восстанавливать его
//! из высот дороже и ненадёжнее, чем не затирать. Наружу счётчик виден как
//! тег [`TAG_BUILDING`] в обоих слоях — ровно то, что вернул бы оригинал.
//!
//! # Допущения (не выводятся из скриптов, `docs/spec/terrain.md` §6)
//!
//! 1. **Кому какой тег проходим.** Семантика `ctpoEqual`/`ctpoGreater`
//!    (dmscript.global:94-95) живёт внутри движка. Рабочая гипотеза спеки:
//!    сухопутные (приоритет 85, `ctpoGreater`) проходят теги `<= 85`, корабли
//!    (87, `ctpoEqual`) — ровно 87. Мы её берём с ОДНИМ исключением: тег 80
//!    (здание) сухопутному непроходим. **Из скриптов это исключение не
//!    выводится — оно взято по наблюдаемому поведению игры**: сквозь дома в
//!    Cossacks не ходят. (Строка `ondestroy.inc:15`, на которую тут раньше
//!    стояла ссылка, доказательством НЕ является: её условие
//!    `ondestroy.inc:13` читает тег 101, а не 80, только при
//!    `gScenario.bexists`, и уже ПОСЛЕ `_misc_PrepareDestroyGameObject`
//!    (miscext2.script:2684), который погасил запись коллизии объекта, — то
//!    есть она чистит рельеф под снесённым зданием на сценарных картах.)
//!    Косвенное подтверждение остальной части гипотезы: юнит, родившийся на
//!    87/109/110, помечается на смерть (miscext.script:420-425).
//!
//!    **Контрдовод, оставленный открытым вопросом владельцу.** Единственный
//!    явный порог проходимости во всех скриптах — unit.script:10082-10083:
//!    `tag := GetMapCollisionTag(x, y, true); f := (tag <
//!    gc_collisiontag_building)`. Он отсекает и 80, и **85**
//!    (`gc_collisiontag_stretchland` = 85, dmscript.global:91), то есть
//!    говорит «< 80», а не «<= 85». Контекст узкий — это проверка точки сбора
//!    у транспорта, а не общее правило, поэтому код по нему не менялся.
//!
//!    Оговорка про последствия: **пока 85 не пишем МЫ САМИ** — своего
//!    источника этого тега у нас нет. Раньше здесь стояло «тег 85 в карту не
//!    пишет ни один скрипт», и это неверно: `doexplode.inc:100-107` — это
//!    `case collisionTag of` по тегу, ПРОЧИТАННОМУ ИЗ КАРТЫ
//!    (`GetMapCollisionTagInRadius(px, pz, 1, True)`, там же :30), с веткой
//!    `gc_collisiontag_stretchland, gc_collisiontag_bridge` (:106) и
//!    авторским комментарием про тег, встреченный на реальной карте (:107);
//!    такой же `case` — в `doexplodecustom.inc:85`. Значит 85 в карту, судя
//!    по всему, кладёт движок, и на импортированной карте выбор станет
//!    наблюдаем. Остальные употребления константы — приоритет мувера, а не
//!    запись в карту: `SetGroupCollisionPriorityByHandle`
//!    (squad.script:734, serial.script:246) и кисть растяжки
//!    `SetStretchBrushCollisionPriority` (gui/menu.inc/onmousedown.inc:594-595).
//! 2. **Интерполяция высоты внутри тайла** (`RayCastHeight`) — билинейная по
//!    четырём вершинам тайла. Влияет на бонус дальности по цели между
//!    вершинами.
//! 3. **Единицы и форма кисти `MapDrawCollision(x, z, tag, radius, bLayer)`**
//!    НЕ УСТАНОВЛЕНЫ. Гипотеза «radius в полуклетках» не держится:
//!    miscext2.script:1761 зовёт `MapDrawCollision(x, z,
//!    gc_collisiontag_wall, 0.5, false)` с ДРОБНЫМ радиусом. Известно только,
//!    что рельеф и вода красятся `radius = 1` (texturemap.inc:83-128), а
//!    заливка карманов и берег — `radius = 0` (texturemap.inc:150,172,
//!    misc.script:5203-5205); значит `1` красит больше одной полуклетки. Мы
//!    красим ровно те полуклетки, что перечислены в вызовах, то есть ведём
//!    себя как `radius = 0` везде. Если кисть радиуса 1 — это квадрат 3×3,
//!    стена вокруг крутой вершины и пятно воды у оригинала шире нашего на
//!    полуклетку с каждой стороны.
//!
//! # Высоты
//!
//! Хранятся ПО ВЕРШИНАМ тайлов, массив `(W+1) × (H+1)`. У оригинала они
//! вещественные; у нас — [`Fx`] (Q32.32), правило 1 CLAUDE.md действует и
//! здесь. Константы генерации (generatemap.inc:4-7, texturemap.inc:29-31)
//! вносятся точными дробями — см. [`plateau_height`] и соседей.
//!
//! Файл — каркас: [`Map`], её поля и базовая адресация. Механики разнесены по
//! подмодулям: [`consts`] (числа и адресация полуклеток), [`mask`] (маска
//! местности), [`tags`] (теги и занятость), [`height`] (рельеф, вода, гладь)
//! и [`water`] (карманы, берег, рамка). Дробление механическое (N-T2),
//! поведение то же; подмодули — дети `map`, приватные поля им видны.

use crate::fx::{Fx, V2};
use serde::{Deserialize, Serialize};

pub mod consts;
pub mod height;
pub mod mask;
pub mod stamp;
pub mod tags;
pub mod water;

// Фасад: пути `sim::map::*`, которыми пользуются клиент, инструменты и тесты,
// сохранены реэкспортом — ни один вызывающий файл править не пришлось.
pub use consts::*;
pub use mask::*;

/// Сколько водных полей укладывается в сторону карты (округление вверх:
/// у оригинала массив фиксированный `640 div 2`, у нас — по размеру карты).
fn field_span(side: u32) -> usize {
    (side as usize).div_ceil(WATER_FIELD_SIZE as usize)
}

/// Центр отдельного водного поля штампа в мировых координатах.
/// Площадь поля равна `WATER_FIELD_SIZE` × `WATER_FIELD_SIZE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StampWaterField {
    pub x: Fx,
    pub y: Fx,
    pub z: Fx,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Map {
    width: u32,
    height: u32,
    /// Теги слоя ЮНИТОВ, полуклетки `2W × 2H`, row-major.
    tags: Vec<u8>,
    /// Теги слоя ЗДАНИЙ, тот же размер и порядок.
    tags_buildings: Vec<u8>,
    /// Счётчик зданий, накрывших полуклетку. Наружу виден как
    /// [`TAG_BUILDING`] в обоих слоях; счётчик, а не флаг — чтобы снос снимал
    /// ровно своё (валидация постановки пересечений не допускает, но
    /// насыщение дешевле молчаливой порчи).
    occupied: Vec<u8>,
    /// То же для СТЕН — отдельный счётчик, потому что в оригинале сегмент
    /// стены пишет в карту коллизий тег `Priority = 95`
    /// (`gc_collisiontag_wall`, `data/objects/buildings/eurswa_01.prop`,
    /// секция `collisionmaskproperty`), а обычное здание — 80
    /// (`ref/refbuilding.prop:43`). Разница НАБЛЮДАЕМА: блок постановки стен
    /// требует, чтобы в квадрате `4+margin` полуклеток вокруг якоря не было
    /// ни одной клетки с тегом ИМЕННО `gc_collisiontag_building`
    /// (misc.script:4706), и если бы соседний сегмент читался как здание,
    /// второй сегмент стены нельзя было бы поставить вовсе. Пакет Я2 этого
    /// не замечал: без постановки кластера стены в карту клал только сценарий.
    #[serde(default)]
    occupied_wall: Vec<u8>,
    /// Высоты по вершинам тайлов, `(W+1) × (H+1)`, row-major.
    heights: Vec<Fx>,
    /// Водные поля — гладь воды клетками [`WATER_FIELD_SIZE`] × 2 тайла
    /// (`bWaterMap`, generatemap.inc:646-709), row-major
    /// `ceil(W/2) × ceil(H/2)`.
    ///
    /// Это ДАННЫЕ КАРТЫ, а не рендера: оригинал считает их в том же проходе
    /// генерации, что высоты, и держит рядом с ними. Коллизия их не читает
    /// (она идёт по высотам вершин, [`Map::apply_mask_collision`]), но без
    /// них клиент не знает, где рисовать воду, а восстановить их из высот
    /// нельзя — критерий у оригинала другой (`b > 0`, а не `h < -0.25`).
    water_fields: Vec<bool>,
    /// Отсортированы по Z для поиска полей, пересекающих строку луча.
    stamp_waters: Vec<StampWaterField>,
}

impl Map {
    /// Открытое ровное поле width×height: все теги 0, все высоты 0.
    pub fn open(width: u32, height: u32) -> Self {
        assert!(width > 0 && height > 0, "пустая карта");
        let cells = (width as usize) * (height as usize) * 4;
        let verts = (width as usize + 1) * (height as usize + 1);
        let fields = field_span(width) * field_span(height);
        Map {
            width,
            height,
            tags: vec![TAG_NONE; cells],
            tags_buildings: vec![TAG_NONE; cells],
            occupied: vec![0; cells],
            occupied_wall: vec![0; cells],
            heights: vec![Fx::ZERO; verts],
            water_fields: vec![false; fields],
            stamp_waters: Vec::new(),
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Тайлов на карте (решётка юнитов индексируется этим числом).
    pub fn tiles(&self) -> usize {
        (self.width as usize) * (self.height as usize)
    }

    /// Полуклеток по оси X (`2W`).
    pub fn half_width(&self) -> i32 {
        self.width as i32 * HALF_PER_TILE
    }

    /// Полуклеток по оси Y (`2H`).
    pub fn half_height(&self) -> i32 {
        self.height as i32 * HALF_PER_TILE
    }

    /// Полуклеток всего (`4WH`).
    pub fn half_cells(&self) -> usize {
        self.tags.len()
    }

    /// Линейный индекс тайла; None вне карты.
    pub fn idx(&self, tx: i32, ty: i32) -> Option<usize> {
        if tx < 0 || ty < 0 || tx >= self.width as i32 || ty >= self.height as i32 {
            None
        } else {
            Some(ty as usize * self.width as usize + tx as usize)
        }
    }

    /// Линейный индекс полуклетки; None вне карты.
    pub fn half_idx(&self, hx: i32, hz: i32) -> Option<usize> {
        if hx < 0 || hz < 0 || hx >= self.half_width() || hz >= self.half_height() {
            None
        } else {
            Some(hz as usize * self.half_width() as usize + hx as usize)
        }
    }

    // ---- Тайловые утилиты ----------------------------------------------

    /// Тайл, в котором лежит точка (floor).
    pub fn tile_of(pos: V2) -> (i32, i32) {
        (pos.x.floor().to_num::<i32>(), pos.y.floor().to_num::<i32>())
    }

    /// Центр тайла.
    pub fn tile_center(tx: i32, ty: i32) -> V2 {
        let half = Fx::ONE / 2;
        V2::new(Fx::from_num(tx) + half, Fx::from_num(ty) + half)
    }

    /// Зажать точку в границы карты: [0, width) × [0, height).
    pub fn clamp(&self, p: V2) -> V2 {
        let max_x = Fx::from_num(self.width) - Fx::DELTA;
        let max_y = Fx::from_num(self.height) - Fx::DELTA;
        V2::new(p.x.clamp(Fx::ZERO, max_x), p.y.clamp(Fx::ZERO, max_y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_and_blocking() {
        let mut m = Map::open(4, 3);
        assert!(m.is_blocked(-1, 0));
        assert!(m.is_blocked(4, 0));
        assert!(!m.is_blocked(3, 2));
        m.set_blocked(3, 2, true);
        assert!(m.is_blocked(3, 2));
        assert_eq!(m.idx(3, 2), Some(11));
    }

    #[test]
    fn tile_of_floor_and_clamp() {
        assert_eq!(Map::tile_of(V2::from_int(3, 2)), (3, 2));
        let m = Map::open(8, 8);
        let p = m.clamp(V2::from_int(100, -5));
        let (tx, ty) = Map::tile_of(p);
        assert_eq!((tx, ty), (7, 0), "clamp обязан оставлять точку в карте");
    }
}
