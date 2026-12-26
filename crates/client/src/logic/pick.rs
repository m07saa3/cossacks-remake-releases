//! Пик объекта под курсором: луч против КОРОБКИ, а не круг на земле
//! (`_control_GetUnitUnderCursor`, `control.script:164-274`).
//!
//! Оригинал стреляет лучом «камера → точка под мышью» и проверяет пересечение
//! с AABB объекта (`GetGameObjectRayCastAABBByHandle`, `:184`). Коробка —
//! АВТОРСКАЯ, из `.prop`: у эталона юнита это
//! `(-0.25, -0.1, -0.25) … (0.25, 0.90, 0.25)` тайла
//! (`objects/ref/refunit.prop:83-92`), то есть узкий столбик В РОСТ. Из 140
//! файлов `data/objects/units/*.prop` свою коробку задают только 14 —
//! артиллерия и корабли; вся пехота и конница живут эталонной.
//!
//! Свою коробку класса клиент читает из `.prop` игрока
//! (`game::class_pick_boxes` клиента) и кладёт во взгляд
//! ([`crate::logic::UnitView::pick_box`], [`apply_class_boxes`]). У пяти
//! наземных классов с авторской коробкой она ШИРЕ и НИЖЕ эталонной: пушка и
//! рамочная пушка `(-0.35, 0.1, -0.35) … (0.35, 0.6, 0.35)`, гаубица
//! `(-0.35, 0, -0.35) … (0.35, 0.7, 0.35)`, мортира
//! `(-0.25, 0, -0.25) … (0.25, 0.5, 0.25)`, многостволка
//! `(-0.4, 0.05, -0.4) … (0.4, 0.75, 0.4)` — числа запинены тестом
//! `tests/pick_boxes.rs` по самим файлам игры.
//!
//! Коробка из `.prop` — ОКОНЧАТЕЛЬНАЯ для всего, что попадает в ядро.
//! Единственный рантайм-сеттер юнита `SetGameObjectCustomBoundingAABBByHandle`
//! стои́т в `SetCustomCollisionInertia` (`units/unit.inc/initial.inc:21-56`,
//! раздувает X и Z до ±`gc_collision_radius_default*фактор`, `:47-54`), но
//! зовётся он ровно из одного места — из-под `if (_unit_IsWaterUnit(myHnd))`,
//! и ветки `else` у того блока нет (`:239-257`). То есть трогает он только
//! КОРАБЛИ; у пехоты, конницы и артиллерии коробка на протяжении жизни та,
//! что записана в файле.
//!
//! Отсюда наблюдаемая разница с нашим прежним кругом радиуса
//! `max(r*1.6, 0.35)` на земле: у оригинала кликается ВЕСЬ силуэт до высоты
//! 0.9 тайла, поэтому всадник и пикинёр берутся тычком в корпус, а не только
//! под ноги.
//!
//! Порядок выбора победителя тоже не «ближайший»: считается
//! `relativeDst = (1 + dist) / prio`, где `dist` — расстояние от ТОЧКИ ПОД
//! МЫШЬЮ до позиции объекта, а `prio` — приоритет вида цели (`:180`, `:188`,
//! `:258-265`). Ноль приоритета выбрасывает кандидата вовсе (`:258`).

/// Луч мыши: глаз камеры (`GetCameraAbsolutePosition`, `:172`) и точка на
/// земле под курсором (`GetCurrentMouseWorldCoord`, `:170`). Мир 2D `(x, y)`
/// лежит на плоскости XZ, поэтому Y здесь — высота.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ray {
    pub eye: (f32, f32, f32),
    pub ground: (f32, f32, f32),
}

impl Ray {
    /// Луч из глаза через точку на земле.
    pub fn new(eye: (f32, f32, f32), ground: (f32, f32)) -> Self {
        Ray {
            eye,
            ground: (ground.0, 0.0, ground.1),
        }
    }

    /// Отвесный луч сверху — запасной вариант там, где камеры нет (тесты,
    /// headless): проверяет ровно след коробки на земле.
    pub fn vertical(ground: (f32, f32)) -> Self {
        Ray {
            eye: (ground.0, 1000.0, ground.1),
            ground: (ground.0, 0.0, ground.1),
        }
    }

    /// Локальная коробка корпуса поворачивается вместе с курсом корабля.
    pub fn in_unit_frame(self, unit: &crate::logic::UnitView) -> (Self, (f32, f32)) {
        if !unit.naval.is_water() {
            return (self, (unit.x, unit.y));
        }
        let (fx, fz) = unit.facing;
        let local = |(x, y, z): (f32, f32, f32)| {
            let (dx, dz) = (x - unit.x, z - unit.y);
            (-fz * dx + fx * dz, y, -fx * dx - fz * dz)
        };
        (
            Self {
                eye: local(self.eye),
                ground: local(self.ground),
            },
            (0., 0.),
        )
    }

    fn dir(&self) -> (f32, f32, f32) {
        (
            self.ground.0 - self.eye.0,
            self.ground.1 - self.eye.1,
            self.ground.2 - self.eye.2,
        )
    }
}

/// Эталонная коробка юнита (`objects/ref/refunit.prop:83-92`), тайлы.
pub const UNIT_MIN: (f32, f32, f32) = (-0.25, -0.1, -0.25);
pub const UNIT_MAX: (f32, f32, f32) = (0.25, 0.90, 0.25);

/// Эталонная коробка ОБЪЕКТА ОКРУЖЕНИЯ — дерева, камня, клетки поля
/// (`objects/ref/refenv.prop:83-92`), тайлы.
///
/// Столбик 1×2.1×1 тайла вокруг комля, а НЕ габарит модели: у сосны крона
/// уходит на четыре-шесть тайлов вверх, но кликается только нижняя часть
/// ствола. Секция `collisionmeshproperty` шаблона задаёт
/// `BoundingData = cbdCustom`, `UseCustAABBinSP = True`, то есть луч мыши
/// (`GetGameObjectRayCastAABBByHandle`, `control.script:184`) проверяется
/// против ЭТОЙ коробки, а не против меша.
///
/// Свою секцию заводят РОВНО 23 файла из 354: клетка поля и 22 россыпи
/// камня — их отдаёт [`env_box_for`].
pub const ENV_MIN: (f32, f32, f32) = (-0.5, -0.1, -0.5);
pub const ENV_MAX: (f32, f32, f32) = (0.5, 2.0, 0.5);

/// Коробка клика объекта — `CustomBoundingAABBMin/Max` его `.prop`, тайлы.
///
/// Вертикаль в этих числах — ВТОРАЯ координата (Y), как и у нас: у эталона
/// юнита Y идёт −0.1…0.90 (рост) при симметричных ±0.25 по X и Z
/// (`objects/ref/refunit.prop:83-92`), у пушки Y = 0.1…0.6 при ±0.35
/// (`objects/units/cannon.prop:49-54`), у барака Y = 0.05…2.45
/// (`objects/buildings/ausbar.prop:65-70`). Поэтому оси `.prop` ложатся на
/// наши один в один, без перестановки (в отличие от осей МЕШЕЙ, где вверх —
/// z: `client::vat::to_bevy`).
///
/// Коробка живёт в МИРОВЫХ осях, без разворота по yaw, и это законно ровно
/// потому, что у всех НАЗЕМНЫХ классов она симметрична по X и Z: ±0.25 у
/// эталона, ±0.35 у пушки, ±0.4 у многостволки. Проверено числом, а не на
/// слово (`tests/pick_boxes.rs::land_boxes_are_symmetric_so_yaw_does_not_matter`)
/// — и заодно опровергнуто для КОРАБЛЕЙ: у шести из девяти нос и корма разной
/// длины (`battleship.prop` даёт −3.0…3.5 по Z). Их коробку вращает `Ray::in_unit_frame`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitBox {
    pub min: (f32, f32, f32),
    pub max: (f32, f32, f32),
}

impl HitBox {
    /// Эталонная коробка юнита: своя есть только у 14 файлов из 140
    /// (`data/objects/units/*.prop`) — пять артиллерийских и девять
    /// корабельных; вся пехота и конница живут этой.
    pub const UNIT: HitBox = HitBox {
        min: UNIT_MIN,
        max: UNIT_MAX,
    };

    /// Эталонная коробка объекта окружения ([`ENV_MIN`], [`ENV_MAX`]).
    pub const ENV: HitBox = HitBox {
        min: ENV_MIN,
        max: ENV_MAX,
    };

    /// Россыпь камня (`env/stones*.prop`, `env/stonesdesert*.prop` — 22 файла
    /// с одинаковыми числами): шире дерева в плане и ВЧЕТВЕРО ниже.
    pub const ENV_STONES: HitBox = HitBox {
        min: (-0.6, -0.1, -0.6),
        max: (0.6, 0.6, 0.6),
    };

    /// Клетка поля (`env/field.prop:16-25`) — куб ±0.5 тайла.
    pub const ENV_FIELD: HitBox = HitBox {
        min: (-0.5, -0.5, -0.5),
        max: (0.5, 0.5, 0.5),
    };

    /// Пересекает ли луч эту коробку, стоящую в точке `at` на земле.
    pub fn hits(&self, ray: Ray, at: (f32, f32)) -> bool {
        ray_hits_box(ray, at, self.min, self.max)
    }

    /// Высота коробки в тайлах — по ней сверяется «попасть по верху».
    pub fn height(&self) -> f32 {
        self.max.1 - self.min.1
    }
}

impl Default for HitBox {
    fn default() -> Self {
        HitBox::UNIT
    }
}

/// Коробка класса из его `.prop` (`importer::PropShape`).
///
/// `custom = false` — ключей `CustomBoundingAABB*` в файле НЕТ, и тогда
/// действует эталон ШАБЛОНА, а не то, что лежит в `PropShape::default`: у
/// шаблона юнитов это столбик в рост (`refunit.prop`), а `PropShape` по
/// умолчанию отдаёт куб ±0.5 шаблона ЗДАНИЙ (`refbuilding.prop:85-94`).
/// Перепутать их — значит раздуть коробку пехоты вдвое по ширине и укоротить
/// по росту, поэтому ветка здесь, а не у вызывающего.
pub fn hit_box_from_aabb(min: [f32; 3], max: [f32; 3], custom: bool) -> HitBox {
    if !custom {
        return HitBox::UNIT;
    }
    HitBox {
        min: (min[0], min[1], min[2]),
        max: (max[0], max[1], max[2]),
    }
}

/// Коробка ОБЪЕКТА ОКРУЖЕНИЯ по его sid.
///
/// Таблицей, а не чтением файла, по одной причине: у окружения ключи
/// `CustomBoundingAABB*` записаны ВЛОЖЕННОЙ структурой
/// (`CustomBoundingAABBMin : struct.begin / X = …`), а `importer::shape_from_prop`
/// понимает только плоскую запись `CustomBoundingAABBMin.X = …`, которой
/// пользуются здания и артиллерия. Разбор чужого крейта — не наша полоса,
/// поэтому числа выписаны сюда и запинены по САМИМ файлам игры
/// (`crates/client/tests/pick_boxes.rs`): своей секции нет ни у одного
/// дерева, а из 354 файлов `data/objects/env/*.prop` её заводят ровно 23 —
/// `field` и 22 россыпи камня.
pub fn env_box_for(sid: &str) -> HitBox {
    if sid.eq_ignore_ascii_case("field") {
        return HitBox::ENV_FIELD;
    }
    // `stones`, `stones1..10`, `stonesdesert`, `stonesdesert1..10` — 22 файла.
    // Хвостовой номер варианта отбрасывается, «морская» россыпь `stonessea`
    // своей коробки НЕ заводит и живёт эталоном.
    let stem = sid.trim_end_matches(|c: char| c.is_ascii_digit());
    if stem.eq_ignore_ascii_case("stones") || stem.eq_ignore_ascii_case("stonesdesert") {
        return HitBox::ENV_STONES;
    }
    HitBox::ENV
}

/// Локальная коробка фактического варианта ворот, в тайлах.
/// `objects/buildings/*ga_14.prop:40-45`, `_15:44-49`, `_16:46-51`
/// (ukrwga:54-59), `_17:48-53`. Числа не зависят от маски в кэше
/// классов; тест `gate_local_boxes_match_props` сверяет их с импортом.
pub fn gate_local_box(sid: &str, variation: u8) -> Option<HitBox> {
    if !(14..=17).contains(&variation) {
        return None;
    }
    let (x, z) = match sid {
        "eursga" => (2.0, 0.7),
        "russga" | "tursga" | "ukrwga" => (1.1, 0.6),
        _ => return None,
    };
    Some(HitBox {
        min: (-x, 0.0, -z),
        max: (x, 2.25, z),
    })
}

/// Ориентированная коробка ворот. `UseCustTransformed=True`: путь
/// 0x652244 → 0x81f95c исключает масштаб модели, преобразует восемь углов;
/// 0x4c5798 проверяет пересечение с преобразованными гранями.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrientedPickBox {
    local: HitBox,
    sin: f32,
    cos: f32,
}

impl OrientedPickBox {
    pub fn new(sid: &str, variation: u8) -> Option<Self> {
        let local = gate_local_box(sid, variation)?;
        let dir = sim::rotate::dir_from_roll(sim::building::wall_variation_roll(variation));
        Some(Self {
            local,
            sin: dir.x.to_num::<f32>(),
            cos: dir.y.to_num::<f32>(),
        })
    }

    pub fn raise(&mut self, height: f32) {
        self.local.min.1 += height;
        self.local.max.1 += height;
    }

    /// Авторская коробка здания (`CustomBoundingAABB`, `DefaultRollAngle`).
    /// Поворот в XZ по конвенции `rotate::dir_from_roll`, без масштаба меша.
    pub fn from_prop(min: [f32; 3], max: [f32; 3], roll_deg: f32) -> Self {
        let (sin, cos) = roll_deg.to_radians().sin_cos();
        Self {
            local: HitBox {
                min: (min[0], min[1], min[2]),
                max: (max[0], max[1], max[2]),
            },
            sin,
            cos,
        }
    }

    pub fn hits(&self, ray: Ray, at: (f32, f32)) -> bool {
        self.hit_t(ray, at).is_some()
    }

    pub fn hit_t(&self, ray: Ray, at: (f32, f32)) -> Option<f32> {
        // Обратный yaw переводит луч в локальные оси без вращения коробки.
        // Поэтому пустой угол охватывающей AABB диагональных ворот не кликается.
        let to_local = |(x, y, z): (f32, f32, f32)| {
            let (x, z) = (x - at.0, z - at.1);
            (self.cos * x - self.sin * z, y, self.sin * x + self.cos * z)
        };
        ray_box_t(
            Ray {
                eye: to_local(ray.eye),
                ground: to_local(ray.ground),
            },
            (0.0, 0.0),
            self.local.min,
            self.local.max,
        )
    }

    pub fn world_bounds(&self) -> HitBox {
        let sin = self.sin.abs();
        let cos = self.cos.abs();
        let x = cos * self.local.max.0 + sin * self.local.max.2;
        let z = sin * self.local.max.0 + cos * self.local.max.2;
        HitBox {
            min: (-x, self.local.min.1, -z),
            max: (x, self.local.max.1, z),
        }
    }
}

/// Складские коробки при отсутствии копии игры: `.prop:56–61,113`.
/// Значения в тайлах; масштаб модели к ним не применяется.
pub fn store_pick_box(sid: &str) -> Option<OrientedPickBox> {
    let (min, max, roll) = match sid {
        "eursto" => ([-1.30, -0.55, -0.30], [0.15, 0.85, 1.50], 45.0),
        "russto" => ([-1.35, -0.55, -0.35], [0.15, 0.80, 1.50], 45.0),
        "tursto" => ([-0.90, 0.0, -1.05], [0.85, 1.30, 1.00], 225.0),
        "spasto" => ([-1.15, -0.05, -0.95], [1.50, 1.10, 0.55], 135.0),
        _ => return None,
    };
    Some(OrientedPickBox::from_prop(min, max, roll))
}

pub type GatePickBox = OrientedPickBox;

/// Охватывающая AABB для проверки габарита, включая разворот по yaw.
pub fn gate_world_box(sid: &str, variation: u8) -> Option<HitBox> {
    Some(GatePickBox::new(sid, variation)?.world_bounds())
}

/// Разложить коробки классов по взглядам юнитов.
///
/// [`crate::logic::UnitView::pick_box`] — единственное поле взгляда, которое
/// приходит НЕ из мира, а из `.prop` игрока, поэтому его проставляет клиент
/// сразу после сборки взглядов (`game::pump`). Класса нет в таблице (её ещё
/// не собрали или копии игры нет) — остаётся эталонная коробка.
pub fn apply_class_boxes(units: &mut [crate::logic::UnitView], boxes: &[HitBox]) {
    for u in units.iter_mut() {
        if let Some(b) = boxes.get(u.class as usize) {
            u.pick_box = *b;
        }
    }
}

/// Пересекает ли луч коробку, стоящую в точке `at` на земле.
pub fn ray_hits_box(ray: Ray, at: (f32, f32), min: (f32, f32, f32), max: (f32, f32, f32)) -> bool {
    ray_box_t(ray, at, min, max).is_some()
}

/// Параметр `t` ближней грани коробки, стоящей в точке `at` на земле, — или
/// `None`, если луч мимо. `t` считается в единицах `ray.dir()`, поэтому
/// сравнивать между собой можно только попадания ОДНОГО луча (нам ровно это и
/// нужно: кто из объектов ближе к камере).
///
/// Плитный алгоритм (slab): по каждой оси считается отрезок параметров `t`,
/// на котором луч внутри плиты, и берётся пересечение отрезков. Годится
/// `0 <= t <= 1` — коробка ЗА камерой не кликается, и коробка ЗА ТОЧКОЙ НА
/// ЗЕМЛЕ тоже: оригинал стреляет ОТРЕЗКОМ «камера → точка под мышью»
/// (`GetGameObjectRayCastAABBByHandle(goHnd, cPos, mPos)`,
/// `control.script:184`), а не бесконечным лучом. Без верхней границы
/// подземный поддон коробки (`refenv.prop` даёт `Y = -0.1`) ловил мышь,
/// наведённую ПЕРЕД объектом.
pub fn ray_box_t(
    ray: Ray,
    at: (f32, f32),
    min: (f32, f32, f32),
    max: (f32, f32, f32),
) -> Option<f32> {
    let d = ray.dir();
    let o = ray.eye;
    let lo = (at.0 + min.0, min.1, at.1 + min.2);
    let hi = (at.0 + max.0, max.1, at.1 + max.2);
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (o, d, lo, hi) in [
        (o.0, d.0, lo.0, hi.0),
        (o.1, d.1, lo.1, hi.1),
        (o.2, d.2, lo.2, hi.2),
    ] {
        if d.abs() < 1e-9 {
            // Луч параллелен плите: либо начало внутри неё, либо промах.
            if o < lo || o > hi {
                return None;
            }
            continue;
        }
        let (a, b) = ((lo - o) / d, (hi - o) / d);
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        t0 = t0.max(a);
        t1 = t1.min(b);
        if t0 > t1 {
            return None;
        }
    }
    Some(t0)
}

/// `relativeDst = (1 + dist) / prio` (`control.script:260`).
///
/// `dist` — расстояние от точки под мышью до позиции объекта (`:188`), а не
/// длина луча. Меньше — лучше; нулевой приоритет отбрасывается ДО этого
/// (`:258`), поэтому здесь он не проверяется.
pub fn relative_dst(dist: f32, prio: f32) -> f32 {
    (1.0 + dist) / prio
}

/// Приоритет по умолчанию (`:180`) — им идут все обычные цели.
pub const PRIO_DEFAULT: f32 = 0.5;

#[cfg(test)]
mod tests {
    use super::*;

    /// Числа эталонной коробки — из `.prop`, а не на глаз
    /// (`objects/ref/refunit.prop:83-92`).
    #[test]
    fn unit_box_comes_from_the_reference_prop() {
        assert_eq!(UNIT_MIN, (-0.25, -0.1, -0.25));
        assert_eq!(UNIT_MAX, (0.25, 0.90, 0.25));
        // Коробка УЗКАЯ и ВЫСОКАЯ: полтайла в плане, почти тайл в высоту.
        assert_eq!(UNIT_MAX.0 - UNIT_MIN.0, 0.5);
        assert!(UNIT_MAX.1 - UNIT_MIN.1 > UNIT_MAX.0 - UNIT_MIN.0);
        assert_eq!(PRIO_DEFAULT, 0.5, "control.script:180");
    }

    /// Ради чего кирпич: наклонный луч задевает КОРПУС, хотя на землю он
    /// приходит в стороне от следа коробки.
    #[test]
    fn slanted_ray_hits_the_body_not_only_the_feet() {
        // Камера сзади-сверху, юнит в начале координат.
        let eye = (0.0, 6.0, -6.0);
        // Луч приходит на землю в 0.5 тайла ЗА юнитом — прежний круг
        // радиуса 0.35 такой клик не поймал бы.
        let ray = Ray::new(eye, (0.0, 0.5));
        assert!(
            ray_hits_box(ray, (0.0, 0.0), UNIT_MIN, UNIT_MAX),
            "клик в корпус обязан попадать"
        );
        // А тот же луч мимо по X — не попадает.
        let miss = Ray::new(eye, (2.0, 0.5));
        assert!(!ray_hits_box(miss, (0.0, 0.0), UNIT_MIN, UNIT_MAX));
    }

    /// Отвесный луч проверяет ровно след коробки: ±0.25 тайла.
    #[test]
    fn vertical_ray_tests_the_footprint() {
        let hit = Ray::vertical((0.2, 0.0));
        assert!(ray_hits_box(hit, (0.0, 0.0), UNIT_MIN, UNIT_MAX));
        let miss = Ray::vertical((0.26, 0.0));
        assert!(!ray_hits_box(miss, (0.0, 0.0), UNIT_MIN, UNIT_MAX));
        // Ровно на кромке — попадание (границы включены).
        let edge = Ray::vertical((0.25, 0.0));
        assert!(ray_hits_box(edge, (0.0, 0.0), UNIT_MIN, UNIT_MAX));
    }

    /// Коробка ЗА камерой не кликается: годится только `t >= 0`.
    #[test]
    fn box_behind_the_camera_is_not_picked() {
        let ray = Ray::new((0.0, 6.0, -6.0), (0.0, 0.0));
        // Юнит в 20 тайлах ЗА камерой — луч туда не идёт.
        assert!(!ray_hits_box(ray, (0.0, -20.0), UNIT_MIN, UNIT_MAX));
    }

    /// Коробка пушки из `.prop` — ШИРЕ эталонной по краям и НИЖЕ по верху,
    /// и обе стороны обязаны сойтись (`objects/units/cannon.prop:49-54`).
    #[test]
    fn artillery_box_is_wider_at_the_sides_and_lower_at_the_top() {
        let cannon = hit_box_from_aabb([-0.35, 0.1, -0.35], [0.35, 0.6, 0.35], true);
        assert_eq!(cannon.min, (-0.35, 0.1, -0.35), "cannon.prop:49-51");
        assert_eq!(cannon.max, (0.35, 0.6, 0.35), "cannon.prop:52-54");

        // Край лафета: 0.3 тайла от центра — по пушке ПОПАДАЕМ, по эталонной
        // коробке (±0.25) тот же тычок уходит в землю.
        let side = Ray::vertical((0.3, 0.0));
        assert!(cannon.hits(side, (0.0, 0.0)), "0.3 тайла — ещё лафет");
        assert!(!HitBox::UNIT.hits(side, (0.0, 0.0)));

        // Верх силуэта: пологий луч идёт над точкой юнита на высоте 0.8 тайла.
        // У пехотинца там ещё корпус (коробка до 0.90), у пушки — уже воздух
        // (до 0.6), и промах здесь — не потеря, а исправление: до кирпича
        // артиллерия ловила клик выше собственного ствола.
        let over = Ray::new((0.0, 1.0, -5.0), (0.0, 20.0));
        assert!(HitBox::UNIT.hits(over, (0.0, 0.0)), "0.8 тайла — корпус");
        assert!(!cannon.hits(over, (0.0, 0.0)), "над пушкой на 0.8 — воздух");

        // Высота как число: у пушки 0.5 тайла против 1.0 у эталона.
        assert_eq!(cannon.height(), 0.5);
        assert_eq!(HitBox::UNIT.height(), 1.0);
    }

    /// Ключей `CustomBoundingAABB*` в файле нет — действует эталон ЮНИТА, а не
    /// куб ±0.5 из `PropShape::default` (тот от шаблона ЗДАНИЙ).
    #[test]
    fn class_without_its_own_box_keeps_the_unit_template() {
        // Ровно то, что отдаёт `importer::PropShape::default()`.
        let b = hit_box_from_aabb([-0.5; 3], [0.5; 3], false);
        assert_eq!(b, HitBox::UNIT);
        assert_eq!(HitBox::default(), HitBox::UNIT);
        assert_eq!(HitBox::UNIT.min, UNIT_MIN);
        assert_eq!(HitBox::UNIT.max, UNIT_MAX);
        // Куб зданий шире эталона юнита вдвое и ниже его — если перепутать,
        // пехота станет кликаться по площади вчетверо большей.
        let cube = hit_box_from_aabb([-0.5; 3], [0.5; 3], true);
        assert!(cube.max.0 > HitBox::UNIT.max.0 && cube.max.1 < HitBox::UNIT.max.1);
    }

    /// Коробки кладутся по индексу КЛАССА; чего в таблице нет — остаётся
    /// эталонным (таблицу ещё не собрали или копии игры нет).
    #[test]
    fn class_boxes_are_laid_out_by_class_index() {
        let cannon = hit_box_from_aabb([-0.35, 0.1, -0.35], [0.35, 0.6, 0.35], true);
        let mut units = [
            crate::logic::tests_support::unit_of_class(0),
            crate::logic::tests_support::unit_of_class(1),
            crate::logic::tests_support::unit_of_class(7),
        ];
        apply_class_boxes(&mut units, &[HitBox::UNIT, cannon]);
        assert_eq!(units[0].pick_box, HitBox::UNIT);
        assert_eq!(units[1].pick_box, cannon, "класс 1 — пушка");
        assert_eq!(units[2].pick_box, HitBox::UNIT, "класса 7 в таблице нет");
        // Пустая таблица (копии игры нет) не портит взгляды.
        apply_class_boxes(&mut units, &[]);
        assert_eq!(units[1].pick_box, cannon);
    }

    /// Победитель — минимум `(1 + dist)/prio`, а не минимум `dist`
    /// (`control.script:258-265`).
    #[test]
    fn winner_is_chosen_by_distance_over_priority() {
        // Дальняя цель с вдвое большим приоритетом обгоняет ближнюю.
        let near = relative_dst(0.5, PRIO_DEFAULT);
        let far = relative_dst(1.5, 2.0 * PRIO_DEFAULT);
        assert!(
            far < near,
            "приоритет перевешивает дистанцию: {far} < {near}"
        );
        // При равном приоритете выигрывает ближняя.
        assert!(relative_dst(0.5, PRIO_DEFAULT) < relative_dst(0.6, PRIO_DEFAULT));
        // Единица в числителе не даёт нулевой дистанции обнулить оценку.
        assert_eq!(relative_dst(0.0, 1.0), 1.0);
    }
}
