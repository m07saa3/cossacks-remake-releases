//! Курсоры оригинала: набор из `data/cursors/cursors.lib` (16 контекстных BMP
//! 32×32 BGRA + 8 стрелок прокрутки `.cur`), смена под целью по дереву
//! `DoUpdateCursor` (controls.md §3.1). Ассеты грузятся из папки игрока и в git
//! НЕ кладутся.
//!
//! Что перенесено из дерева выбора (`doupdatecursor.inc`, порядок веток —
//! сверху вниз, первая сработавшая выигрывает):
//!
//! | № | Ветка оригинала | Курсор | У нас |
//! |---|---|---|---|
//! | 1 | мышь над GUI-элементом (`:6`) | `crDefault` | есть (`hover.over`) |
//! | 3 | призрак здания в руке (`:15-16`) | `crConstruct` | есть |
//! | 4 | режим атаки по земле (`:18-22`) | `crAttack` | есть (защёлка `A`) |
//! | 5 | режим точки сбора (`:24-25`) | `crSetRallyPoint` | ДОЛГ: режима нет (точка сбора у нас — ПКМ при выделенном здании) |
//! | 6 | режим огня по точке (`:27-28`) | `crArtillery` | есть (защёлка `R`) |
//! | 7 | режим охраны, под курсором не враг (`:30-39`) | `crGuard` | есть |
//! | 7б | режим охраны, враг или пусто (`:40-44`) | `crNotGuard` | есть |
//! | 9 | режим патруля (`:50-51`) | `crPatrol` | ДОЛГ: патруля нет в ядре |
//! | 10-11 | враг + захват возможен (`:65-72`) | `crCaptureAttack`/`crCapture` | есть; `_unit_IsUnitsCanCapture` — с отступлением `capture-cursor-only-capable` (см. [`selection_can_capture`]) |
//! | 12 | враг, которого умеем бить (`:74-75`) | `crAttack` | есть (гейт `_unit_SelectedUnitsCanAttack` — тот же, что у ПКМ) |
//! | 13 | крестьянин + ресурс (`:78-86`) | `crGainFood/Wood/Stone` | есть |
//! | 14 | крестьянин + свой недострой (`:89-94`) | `crConstruct` | есть |
//! | 15 | своё здание, куда можно войти (`:96-97`) | `crGoInside` | есть; вместимость считает ядро и кладёт во взгляд (`BuildingView::absorb_free`), тот же предикат берёт ПКМ-приказ `Command::GoInside` |
//! | — | края экрана (`cameracontrol.inc:27-35`) | 8 стрелок | есть |
//! | — | кликабельный виджет GUI (`gui.script:1087`) | `crPress` | ДОЛГ: курсор элемента у нас не ставится вовсе |
//! | — | долгая операция (`gui.script:2493`) | `crWait` | есть: экран загрузки ([`crate::loading`]) |
//!
//! Ассеты грузятся все 24 (лог «курсоры: загружено 24»), не хватает именно
//! ДИСПЕТЧЕРИЗАЦИИ — режимов и предикатов ядра под пять оставшихся веток
//! (5, 9, 15 и два курсора GUI).

use crate::buildings::BuildingRef;
use crate::envnodes::{EnvNodeRef, EnvPickBox};
use crate::game::Game;
use crate::input::SelRes;
use crate::GameDirRes;
use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::Aabb;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::window::{CursorIcon, CustomCursor, CustomCursorImage, PrimaryWindow};
use client::logic::orders;
use std::collections::HashMap;
use std::path::Path;

// Имена курсоров (как в cursors.lib) — роли дерева выбора.
const CR_DEFAULT: &str = "crDefault";
/// Долгая операция (`gui.script:2493`) — экран загрузки ([`crate::loading`]).
const CR_WAIT: &str = "crWait";
const CR_ATTACK: &str = "crAttack";
const CR_GAIN_FOOD: &str = "crGainFood";
const CR_GAIN_WOOD: &str = "crGainWood";
const CR_GAIN_STONE: &str = "crGainStone";
const CR_CONSTRUCT: &str = "crConstruct";
/// Режим обстрела точки (`doupdatecursor.inc:27-28`): курсор один на весь
/// режим, что под ним — неважно. Вторая ветка того же режима (`:47`,
/// `crAttackPoint`) недостижима: её перехватывает эта, стоящая выше, — и
/// курсора с таким именем в `cursors.lib` нет вовсе (24 записи, `crArtillery`
/// :214).
const CR_ARTILLERY: &str = "crArtillery";
/// Режим охраны: под курсором объект и он НЕ враг (`doupdatecursor.inc:30-39`).
const CR_GUARD: &str = "crGuard";
/// Режим охраны над врагом ИЛИ над пустым местом (`:40-44`) — именно так, а не
/// `crDefault`: отказ в оригинале показывается курсором.
const CR_NOT_GUARD: &str = "crNotGuard";
/// Ветка 10 дерева (`doupdatecursor.inc:65-69`): под курсором враг, захват
/// возможен И его умеем бить (вражеский крестьянин). Единственный курсор
/// 64x64, spot (2,8) — загрузчик размер не фиксирует.
const CR_CAPTURE_ATTACK: &str = "crCaptureAttack";
/// Ветка 11 (`:70-71`): захват возможен, а ранить нечем — вражеская пушка.
const CR_CAPTURE: &str = "crCapture";
/// Ветка 15 дерева (`doupdatecursor.inc:96-97`): своё здание, куда можно
/// войти. У нас это шахта с незанятым местом.
const CR_GO_INSIDE: &str = "crGoInside";

/// Одна запись cursors.lib: имя, относительный путь картинки, hotspot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorDef {
    pub name: String,
    pub file: String,
    pub spot: (u16, u16),
}

/// Разбор cursors.lib (текстовый GSC-конфиг): по каждой записи `Name`,
/// `FileIcon`, `SpotX`, `SpotY`. Закомментированные `//FileIcon` пропускаются.
pub fn parse_cursors_lib(text: &str) -> Vec<CursorDef> {
    let mut out: Vec<CursorDef> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with("//") {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "Name" => out.push(CursorDef {
                name: value.to_string(),
                file: String::new(),
                spot: (0, 0),
            }),
            "FileIcon" => {
                if let Some(cur) = out.last_mut() {
                    if cur.file.is_empty() {
                        cur.file = value.to_string();
                    }
                }
            }
            "SpotX" => {
                if let (Some(cur), Ok(x)) = (out.last_mut(), value.parse::<u16>()) {
                    cur.spot.0 = x;
                }
            }
            "SpotY" => {
                if let (Some(cur), Ok(y)) = (out.last_mut(), value.parse::<u16>()) {
                    cur.spot.1 = y;
                }
            }
            _ => {}
        }
    }
    out.retain(|c| !c.file.is_empty());
    out
}

/// Раскодированный курсор: ширина, высота, RGBA сверху вниз, hotspot (x, y).
pub type DecodedCursor = (u32, u32, Vec<u8>, (u16, u16));

/// Декодер `.cur` (ICO-подобный): первая запись, 24/32 bpp, XOR + AND-маска
/// снизу вверх → RGBA сверху вниз, плюс hotspot из заголовка записи.
pub fn decode_cur(bytes: &[u8]) -> Option<DecodedCursor> {
    let u16le = |o: usize| -> Option<u32> {
        Some(u16::from_le_bytes([*bytes.get(o)?, *bytes.get(o + 1)?]) as u32)
    };
    let u32le = |o: usize| -> Option<u32> {
        Some(u32::from_le_bytes([
            *bytes.get(o)?,
            *bytes.get(o + 1)?,
            *bytes.get(o + 2)?,
            *bytes.get(o + 3)?,
        ]))
    };
    if u16le(2)? != 2 || u16le(4)? == 0 {
        return None; // не CUR или нет записей
    }
    let hotx = u16le(10)? as u16;
    let hoty = u16le(12)? as u16;
    let off = u32le(18)? as usize; // dwImageOffset первой записи
    let width = u32le(off + 4)?;
    let bpp = u16le(off + 14)?;
    if width == 0 || width > 256 || (bpp != 24 && bpp != 32) {
        return None;
    }
    // biHeight = 2·height (XOR + AND); высота курсора — половина.
    let height = u32le(off + 8)? / 2;
    if height == 0 || height > 256 {
        return None;
    }
    let xor_start = off + 40; // BITMAPINFOHEADER без палитры
    let row = (width * bpp / 8).div_ceil(4) * 4;
    let and_row = width.div_ceil(32) * 4;
    let and_start = xor_start + (row * height) as usize;
    let need = and_start + (and_row * height) as usize;
    if bytes.len() < need {
        return None;
    }
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    for out_row in 0..height {
        let src = height - 1 - out_row; // снизу вверх
        let xrow = xor_start + (src * row) as usize;
        let arow = and_start + (src * and_row) as usize;
        for x in 0..width {
            let s = xrow + (x * bpp / 8) as usize;
            let d = ((out_row * width + x) * 4) as usize;
            rgba[d] = bytes[s + 2];
            rgba[d + 1] = bytes[s + 1];
            rgba[d + 2] = bytes[s];
            rgba[d + 3] = if bpp == 32 {
                bytes[s + 3]
            } else {
                // AND-маска: бит 1 = прозрачно.
                let bit = (bytes[arow + (x / 8) as usize] >> (7 - (x % 8))) & 1;
                if bit == 1 {
                    0
                } else {
                    255
                }
            };
        }
    }
    Some((width, height, rgba, (hotx, hoty)))
}

/// Набор курсоров игры: имя → готовый `CursorIcon` для окна.
#[derive(Resource, Default)]
pub struct CursorSet {
    by_name: HashMap<String, CursorIcon>,
    /// Текущее имя на окне (чтобы не переустанавливать курсор каждый кадр).
    current: Option<String>,
    loaded: bool,
    /// О пустом наборе уже сказали вслух — второй раз не шумим.
    empty_warned: bool,
}

impl CursorSet {
    #[cfg(test)]
    pub(crate) fn for_input_test() -> Self {
        use bevy::window::SystemCursorIcon as Icon;
        Self {
            by_name: [
                (CR_DEFAULT, Icon::Default),
                (CR_ATTACK, Icon::Crosshair),
                (CR_GAIN_WOOD, Icon::Grab),
                (CR_GO_INSIDE, Icon::Pointer),
                (CR_CONSTRUCT, Icon::Cell),
                (CR_GUARD, Icon::Pointer),
                (CR_NOT_GUARD, Icon::NotAllowed),
            ]
            .into_iter()
            .map(|(name, icon)| (name.to_owned(), CursorIcon::System(icon)))
            .collect(),
            ..default()
        }
    }

    fn icon(&self, name: &str) -> Option<CursorIcon> {
        self.by_name.get(name).cloned()
    }
}

/// Декод одного файла курсора (bmp — 32-битный BGRA, cur — ICO) → RGBA+hotspot.
fn decode_file(path: &Path, spot: (u16, u16)) -> Option<DecodedCursor> {
    let bytes = std::fs::read(path).ok()?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "bmp" => {
            let img = importer::bmp::decode_bmp(&bytes).ok()?;
            Some((img.width, img.height, img.rgba, spot))
        }
        "cur" => decode_cur(&bytes),
        _ => None,
    }
}

/// Загрузка набора из папки игры (один раз). Без копии игры набор пуст —
/// курсор остаётся системным.
pub fn setup(
    game_dir: Res<GameDirRes>,
    mut set: ResMut<CursorSet>,
    mut images: ResMut<Assets<Image>>,
) {
    if set.loaded {
        return;
    }
    set.loaded = true;
    let Some(dir) = game_dir.0.as_deref() else {
        return;
    };
    let lib_path = dir.join("data").join("cursors").join("cursors.lib");
    let Ok(text) = std::fs::read_to_string(&lib_path) else {
        warn!("курсоры: нет {} — курсор системный", lib_path.display());
        return;
    };
    let defs = parse_cursors_lib(&text);
    if defs.is_empty() {
        warn!(
            "курсоры: {} разобрался, но записей в нём нет — курсор системный",
            lib_path.display()
        );
        return;
    }
    for def in defs {
        let rel = def.file.trim_start_matches(".\\").replace('\\', "/");
        let path = dir.join(&rel);
        let Some((w, h, rgba, spot)) = decode_file(&path, def.spot) else {
            // Молчаливый пропуск был причиной «ветки есть, а курсор не
            // меняется»: набор оставался пустым, и `update` выходил первой же
            // строкой, ничего не сказав.
            warn!(
                "курсоры: {} ({}) не раскодировался — курсор {} останется прежним",
                path.display(),
                def.name,
                def.name
            );
            continue;
        };
        // hotspot обязан лежать внутри картинки.
        let hotspot = (spot.0.min(w as u16 - 1), spot.1.min(h as u16 - 1));
        let handle = images.add(Image::new(
            Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            rgba,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        ));
        let icon = CursorIcon::Custom(CustomCursor::Image(CustomCursorImage {
            handle,
            texture_atlas: None,
            flip_x: false,
            flip_y: false,
            rect: None,
            hotspot,
        }));
        set.by_name.insert(def.name, icon);
    }
    if set.by_name.is_empty() {
        warn!("курсоры: ни одна картинка не загрузилась — курсор системный");
    } else {
        info!("курсоры: загружено {}", set.by_name.len());
    }
}

/// Стрелка по тому же направлению, которое получает камера.
fn edge_cursor(d: crate::camera::Dirs) -> Option<&'static str> {
    match (d.left, d.right, d.up, d.down) {
        (true, _, true, _) => Some("crScrollLeftTop"),
        (_, true, true, _) => Some("crScrollRightTop"),
        (true, _, _, true) => Some("crScrollLeftBottom"),
        (_, true, _, true) => Some("crScrollRightBottom"),
        (true, _, _, _) => Some("crScrollLeft"),
        (_, true, _, _) => Some("crScrollRight"),
        (_, _, true, _) => Some("crScrollTop"),
        (_, _, _, true) => Some("crScrollBottom"),
        _ => None,
    }
}

/// Пересечение луча с AABB в ЛОКАЛЬНЫХ осях объекта (slab-метод). Возвращает
/// расстояние до ближней грани; `None` — мимо. Луч задан точкой и НЕ обязан
/// быть нормирован — расстояние в тех же единицах, что `dir`.
///
/// Начало луча внутри коробки считается попаданием с расстоянием 0.
fn ray_aabb(origin: Vec3, dir: Vec3, min: Vec3, max: Vec3) -> Option<f32> {
    let mut t0 = 0.0f32;
    let mut t1 = f32::INFINITY;
    for i in 0..3 {
        let (o, d, lo, hi) = (origin[i], dir[i], min[i], max[i]);
        if d.abs() < 1e-6 {
            if o < lo || o > hi {
                return None; // луч параллелен плите и вне неё
            }
            continue;
        }
        let (mut a, mut b) = ((lo - o) / d, (hi - o) / d);
        if a > b {
            std::mem::swap(&mut a, &mut b);
        }
        t0 = t0.max(a);
        t1 = t1.min(b);
        if t0 > t1 {
            return None;
        }
    }
    Some(t0)
}

/// Расстояние от начала луча до меша сущности: луч переводится в локальные оси
/// объекта (это учитывает и поворот, и масштаб) и проверяется против его AABB.
fn hit_distance(ray: (Vec3, Vec3), tf: &GlobalTransform, aabb: &Aabb) -> Option<f32> {
    let inv = tf.affine().inverse();
    let o = inv.transform_point3(ray.0);
    let d = inv.transform_vector3(ray.1);
    let c = Vec3::from(aabb.center);
    let h = Vec3::from(aabb.half_extents);
    ray_aabb(o, d, c - h, c + h).filter(|&t| t <= 1.0)
}

/// Все попадания по ресурсам и зданиям. Это наш эквивалент связки
/// `GameObjectRayCastMouseRay` + `GetGameObjectRayCastAABBByHandle`
/// (`control.script:164-184`): у дерева крона висит высоко, и проекция
/// курсора на землю уходит далеко за ствол — круг фиксированного радиуса
/// вокруг ствола такую наводку не ловит (спека `docs/spec/input-cursors.md`
/// §3.4, §9 п. 4).
///
/// БАГ ВЛАДЕЛЬЦА 3. Луч проверяется против коробки объекта из его `.prop`
/// ([`crate::envnodes::EnvPickBox`], `client::logic::pick::env_box_for`), а
/// НЕ против габарита меша, как было раньше. У шаблона окружения
/// (`objects/ref/refenv.prop:83-92`) это столбик ±0.5 тайла в плане и 2.1
/// тайла в высоту — нижняя часть ствола; крона сосны выше вчетверо, и по мешу
/// луч цеплял дерево за восемь тайлов до него. Топор загорался над пустой
/// травой, а приказ уходил на дерево, которого игрок не показывал: «область
/// топора не совпадает с областью добычи». Отрезок луча тоже как у оригинала
/// — от камеры ДО точки под мышью, не дальше.
pub struct MeshPick {
    node: Option<sim::NodeId>,
    building: Option<sim::BuildingId>,
}

#[cfg(test)]
impl MeshPick {
    /// Узел ресурса, в который попал луч.
    pub fn node(&self) -> Option<sim::NodeId> {
        self.node
    }

    /// Здание, в которое попал луч (и которое оказалось ближе узла).
    pub fn building(&self) -> Option<sim::BuildingId> {
        self.building
    }
}

fn visit_mesh_hits(
    ray: client::logic::pick::Ray,
    fow: &client::logic::fow::Fow,
    buildings: &[client::logic::BuildingView],
    visible: impl Fn(u8, f32, f32) -> bool,
    env: &Query<(
        &EnvNodeRef,
        &GlobalTransform,
        &EnvPickBox,
        &InheritedVisibility,
    )>,
    bld: &Query<(&BuildingRef, &GlobalTransform, &Aabb, &InheritedVisibility)>,
    mut hit: impl FnMut(f32, MeshPick),
) {
    let eye = Vec3::new(ray.eye.0, ray.eye.1, ray.eye.2);
    let dir = Vec3::new(
        ray.ground.0 - ray.eye.0,
        ray.ground.1 - ray.eye.1,
        ray.ground.2 - ray.eye.2,
    );
    if dir.length_squared() < 1e-12 {
        return;
    }
    for (r, tf, box_, vis) in env.iter() {
        if !vis.get() {
            continue; // снятое со сцены целью не становится
        }
        // Видимость сущности туману БОЛЬШЕ НЕ РАВНА: узел окружения остаётся
        // на сцене до трёх тайлов вглубь черноты, где его гасит пелена
        // материала ([`crate::render::FogVeil`], `fog-of-war.md` §6.2).
        // Поэтому туман спрашивается честно и ТЕМ ЖЕ предикатом, что у пика
        // по земле ([`orders::node_under_cursor`] → `select::in_fog`): под
        // пеленой дерево не цель ни курсору, ни приказу.
        let p = tf.translation();
        if client::logic::select::in_fog(fow, p.x, p.z) {
            continue;
        }
        // Коробка объекта — из `.prop` (`EnvPickBox`), и стои́т она на земле
        // в точке объекта: `UseCustTransformed = False` у шаблона, то есть
        // ни поворот, ни разброс размера её не трогают.
        let mut b = box_.0;
        b.min.1 += p.y;
        b.max.1 += p.y;
        if let Some(t) = client::logic::pick::ray_box_t(ray, (p.x, p.z), b.min, b.max) {
            hit(
                t,
                MeshPick {
                    node: Some(r.0),
                    building: None,
                },
            );
        }
    }
    // Авторская коробка принадлежит слоту здания, а не сущности меша.
    // Фундамент доступен и при отсутствии меша текущей стадии.
    for b in buildings
        .iter()
        .filter(|b| b.alive && visible(b.owner, b.x, b.y))
    {
        if let Some(t) = b.pick_box.and_then(|bounds| bounds.hit_t(ray, (b.x, b.y))) {
            hit(
                t,
                MeshPick {
                    node: None,
                    building: Some(b.id),
                },
            );
        }
    }
    for (r, tf, aabb, vis) in bld.iter() {
        if !vis.get()
            || !buildings.get(r.0.index as usize).is_some_and(|b| {
                b.id == r.0 && b.alive && b.pick_box.is_none() && visible(b.owner, b.x, b.y)
            })
        {
            continue;
        }
        if let Some(t) = hit_distance((eye, dir), tf, aabb) {
            hit(
                t,
                MeshPick {
                    node: None,
                    building: Some(r.0),
                },
            );
        }
    }
}

/// Меши сцены, по которым ищется цель под курсором. Один параметр вместо двух
/// запросов — чтобы КУРСОР и ПРИКАЗ ходили буквально одним путём: «расхождение
/// курсора и приказа = ошибка» (`controls.md` §3.1, конец).
#[derive(bevy::ecs::system::SystemParam)]
pub struct ScenePicks<'w, 's> {
    env: Query<
        'w,
        's,
        (
            &'static EnvNodeRef,
            &'static GlobalTransform,
            &'static EnvPickBox,
            &'static InheritedVisibility,
        ),
    >,
    bld: Query<
        'w,
        's,
        (
            &'static BuildingRef,
            &'static GlobalTransform,
            &'static Aabb,
            &'static InheritedVisibility,
        ),
    >,
}

impl client::logic::select::PickVisibility for crate::fow::FowRes {
    fn los(&self, x: f32, y: f32) -> bool {
        self.shows_world(x, y)
    }

    fn shows(&self, owner: u8, x: f32, y: f32) -> bool {
        self.shows(owner, x, y)
    }
}

impl ScenePicks<'_, '_> {
    /// Ближайший к камере узел или здание для отдельного режима охраны.
    ///
    /// В этом режиме курсор и приказ используют одну точку и один луч.
    pub fn along(
        &self,
        ray: client::logic::pick::Ray,
        fow: &client::logic::fow::Fow,
        buildings: &[client::logic::BuildingView],
        visible: impl Fn(u8, f32, f32) -> bool,
    ) -> MeshPick {
        let mut nearest = None;
        visit_mesh_hits(
            ray,
            fow,
            buildings,
            visible,
            &self.env,
            &self.bld,
            |t, hit| {
                if nearest.as_ref().is_none_or(|(best, _)| t < *best) {
                    nearest = Some((t, hit));
                }
            },
        );
        nearest.map_or(
            MeshPick {
                node: None,
                building: None,
            },
            |(_, hit)| hit,
        )
    }

    /// Общий пик контекстного курсора и ПКМ. Никакого отбора по глубине
    /// до сравнения весов (control.script:180–266).
    pub fn target(
        &self,
        game: &Game,
        selected: &[sim::UnitId],
        side: u8,
        ray: client::logic::pick::Ray,
        fow: &crate::fow::FowRes,
    ) -> orders::WorldTarget {
        let mut pick = orders::WorldPick::new(
            selected,
            &game.units,
            &game.buildings,
            &game.nodes,
            &game.teams,
            side,
            ray,
            fow,
            &game.kill,
            &game.peasants,
            &game.squads,
            &game.building_usages,
        );
        let height = |x, z| game.terrain.height(x, z);
        pick.units(height);
        visit_mesh_hits(
            ray,
            &fow.fow,
            &game.buildings,
            |owner, x, z| fow.shows(owner, x, z),
            &self.env,
            &self.bld,
            |_, hit| {
                if let Some(id) = hit.building {
                    let b = &game.buildings[id.index as usize];
                    pick.building(id, height(b.x, b.y));
                }
                if let Some(id) = hit.node {
                    if let Some(n) = game.nodes.get(id.index as usize) {
                        pick.node(id, height(n.x, n.y));
                    }
                }
            },
        );
        pick.finish()
    }
}

/// Цель охраны под курсором — ОДНА функция на курсор и на приказ.
///
/// «Не враг» считается масками оригинала (`myplmask and enemyplmask`), то есть
/// союзник и свой годятся оба; цель — юнит или здание (`gc_baseid_obj`,
/// `onmousedown.inc:394-399`). `None` — под курсором пусто.
///
/// Возвращает и САМУ цель (`sim::Target`, она едет в `Command::Guard`), и её
/// владельца (по нему считается «не враг» — гейт `onmousedown.inc:398` и
/// развилка курсора `crGuard`/`crNotGuard`, doupdatecursor.inc:30-44).
/// Приоритет юнита над зданием — как у клика выделения.
pub fn guard_target(
    game: &Game,
    ray: client::logic::pick::Ray,
    fow: &crate::fow::FowRes,
    pick: &MeshPick,
) -> Option<(sim::Target, u8)> {
    client::logic::select::click_pick_any(&game.units, ray, fow)
        .and_then(|id| game.units.get(id.index as usize).map(|u| (id, u.owner)))
        .map(|(id, owner)| (sim::Target::Unit(id), owner))
        .or_else(|| {
            pick.building
                .and_then(|id| {
                    game.buildings
                        .get(id.index as usize)
                        .filter(|b| b.alive && b.id == id)
                })
                .or_else(|| orders::building_under_ray(&game.buildings, ray, fow))
                .map(|b| (sim::Target::Building(b.id), b.owner))
        })
}

/// Курсор режима охраны (`doupdatecursor.inc:30-45`): под курсором объект и он
/// НЕ враг → `crGuard`, враг или пусто → `crNotGuard`.
///
/// Развилка стои́т на ТЕХ ЖЕ данных, что и приказ ([`guard_target`]): курсор
/// гаснет в `crNotGuard` ровно там, где клик не даст приказа — расхождение
/// было бы ошибкой по построению (`controls.md` §3.1).
fn guard_cursor(
    game: &Game,
    side: u8,
    ray: client::logic::pick::Ray,
    fow: &crate::fow::FowRes,
    pick: &MeshPick,
) -> &'static str {
    match guard_target(game, ray, fow, pick) {
        Some((_, o)) if !orders::hostile(&game.teams, side, o) => CR_GUARD,
        _ => CR_NOT_GUARD,
    }
}

/// Сторона ячейки скан-сетки в тайлах (`gScanGrid`, `sim::grid`: ячейка —
/// `floor(координата / 4)`).
const SCAN_CELL: f32 = 4.0;
/// Радиус окна `_unit_TestCapture` в ЯЧЕЙКАХ (`rx1 = 3`, unit.script:4741):
/// 7x7 ячеек = 28 тайлов, и проверки дистанции внутри окна НЕТ.
const TEST_CAPTURE_RING: i32 = 3;
/// Сторона того же окна в ячейках.
const TEST_CAPTURE_SIDE: usize = (TEST_CAPTURE_RING as usize) * 2 + 1;
/// Ячеек в окне.
const TEST_CAPTURE_CELLS: usize = TEST_CAPTURE_SIDE * TEST_CAPTURE_SIDE;

/// Ячейка скан-сетки по координате (`_misc_PosToScanGridIndices`).
fn scan_cell(v: f32) -> i32 {
    (v / SCAN_CELL).floor() as i32
}

/// `_unit_IsUnitsCanCapture` (unit.script:9950-9973), половина «кто в
/// выделении».
///
/// **ОТСТУПЛЕНИЕ `capture-cursor-only-capable`** (решение владельца
/// 2026-08-21, `coverage/improvements.ron`): оригинал ищет здесь юнита
/// `not bcapture and not bbuilding`, то есть НЕ спрашивает `bcancapture`, —
/// и потому показывает курсор захвата при выделенных украинских и шотландских
/// крестьянах (`bcapture = False`), которые захватывать не умеют вовсе
/// (`unit.script:2097`, `capture-ally-army.md` §3.5, §7). Мы спрашиваем
/// именно `bcancapture`: курсор обещает ровно то, что случится.
fn selection_can_capture(game: &Game, sel: &[sim::UnitId]) -> bool {
    sel.iter().any(|id| {
        game.units
            .get(id.index as usize)
            .filter(|u| u.alive && u.id == *id)
            .is_some_and(|u| game.capture.unit_can_capture(u.class))
    })
}

/// Владелец, позиция и «стена на последней трети hp» цели — всё, что
/// `_unit_TestCapture` спрашивает у объекта. `None` — цели уже нет.
fn capture_subject(game: &Game, target: sim::Target) -> Option<(u8, (f32, f32), bool)> {
    match target {
        sim::Target::Unit(id) => game
            .units
            .get(id.index as usize)
            .filter(|u| u.alive && u.id == id)
            .map(|u| (u.owner, (u.x, u.y), false)),
        sim::Target::Building(id) => game
            .buildings
            .get(id.index as usize)
            .filter(|b| b.alive && b.id == id)
            .map(|b| {
                // `not (bwall and hp < maxhp/3)` (unit.script:4739): у
                // дострелянной стены скан защитников пропускается целиком.
                //
                // `maxhp` здесь КЛАССОВЫЙ, а оригинал читает
                // `gPlayer[...].objbase[cid][id].maxhp` (`:4739`) — то есть с
                // апгрейдами игрока. Совпадает потому, что апгрейдов на hp
                // стен в игре нет; появятся — порог «последняя треть» уедет, и
                // в `BuildingView` понадобится `maxhp` ВЛАДЕЛЬЦА, а не класса.
                let low =
                    game.capture.building_wall(b.class) && i64::from(b.hp) * 3 < i64::from(b.maxhp);
                (b.owner, (b.x, b.y), low)
            }),
    }
}

/// Цель ЗАБИРАЮТ, а не убивают: `objprop.bcapture` объекта под курсором —
/// первая половина `_unit_IsUnitsCanCapture` (`:9956-9960`).
///
/// У зданий флаг классовый, поэтому недострой сюда не попадает по факту
/// «недострой»: в оригинале ветка курсора тоже читает только `bcapture`
/// (правило «недострой захватывается всегда» живёт в `_misc_CheckCapture`,
/// `artillery-capture.md` §7 — курсор о нём не знает).
fn target_capturable(game: &Game, target: sim::Target) -> bool {
    match target {
        sim::Target::Unit(id) => game
            .units
            .get(id.index as usize)
            .filter(|u| u.alive && u.id == id)
            .is_some_and(|u| game.capture.unit_capturable(u.class)),
        sim::Target::Building(id) => game
            .buildings
            .get(id.index as usize)
            .filter(|b| b.alive && b.id == id)
            .is_some_and(|b| game.capture.building_capturable(b.class)),
    }
}

/// `_unit_TestCapture` (unit.script:4731-4763): рядом с целью нет защитника.
///
/// Окно — 7x7 ЯЧЕЕК скан-сетки вокруг ячейки цели, **дистанция не
/// проверяется** (этим `TestCapture` грубее `_misc_CheckCapture`, который
/// считает радиус 7.9875 тайла). Защитник — `bprotector` (= `not bcapture`),
/// НЕ здание и НЕ враг ВЛАДЕЛЬЦА цели (`:4630`): союзник и нейтрал защищают
/// тоже. Гейт ячейки — маска самого владельца (`:4748`): защитник в ячейке,
/// где нет ни одного объекта владельца, не защищает.
///
/// «Нейтрал защищает тоже» у нас недостижимо: оригинал спрашивает
/// `myplmask and enemyplmask = 0`, а [`orders::hostile`] зовёт врагом любого
/// не-однокомандника — нейтральной стороны в нашей модели игроков нет вовсе.
/// Расхождение системное, не курсорное: так же считает и ядро
/// (`sim::capture::protected`).
///
/// Скан-сетки у клиента нет — ячейки считаются по координатам снимка. Здание
/// при этом лежит в ОДНОЙ ячейке по своей позиции, как и в оригинале
/// (`_unit_ScanGridAddUnit`, unit.script:3145-3148; тот же единственный
/// `scangridx` читает `_unit_CheckCapturersStopProduce`, `:4700`).
fn capture_unprotected(game: &Game, owner: u8, pos: (f32, f32), fow: &crate::fow::FowRes) -> bool {
    let (cx, cy) = (scan_cell(pos.0), scan_cell(pos.1));
    let idx = |x: f32, y: f32| -> Option<usize> {
        let (dx, dy) = (scan_cell(x) - cx, scan_cell(y) - cy);
        (dx.abs() <= TEST_CAPTURE_RING && dy.abs() <= TEST_CAPTURE_RING).then(|| {
            (dy + TEST_CAPTURE_RING) as usize * TEST_CAPTURE_SIDE
                + (dx + TEST_CAPTURE_RING) as usize
        })
    };
    // Ячейка «есть объект владельца» и ячейка «есть защитник» — два разных
    // условия в двух строках оригинала, и защищает только их совпадение.
    let mut owned = [false; TEST_CAPTURE_CELLS];
    let mut guarded = [false; TEST_CAPTURE_CELLS];
    for u in &game.units {
        // `visual_hide` (юнит внутри здания) снимает юнита СО СКАН-СЕТКИ
        // целиком (`_unit_ScanGridProgress`, unit.script:6894-6895), поэтому
        // он не защищает и маску ячейки не даёт.
        if !u.alive || u.hidden || !fow.shows(u.owner, u.x, u.y) {
            continue;
        }
        let Some(k) = idx(u.x, u.y) else { continue };
        if u.owner == owner {
            owned[k] = true;
        }
        if !orders::hostile(&game.teams, owner, u.owner) && game.capture.unit_protector(u.class) {
            guarded[k] = true;
        }
    }
    for b in &game.buildings {
        if !b.alive || b.owner != owner || !fow.shows(b.owner, b.x, b.y) {
            continue;
        }
        if let Some(k) = idx(b.x, b.y) {
            owned[k] = true;
        }
    }
    !(0..TEST_CAPTURE_CELLS).any(|k| owned[k] && guarded[k])
}

/// Ветки 10-11 целиком: можно ли забрать объект под курсором себе.
fn capture_possible(
    game: &Game,
    sel: &[sim::UnitId],
    target: sim::Target,
    fow: &crate::fow::FowRes,
) -> bool {
    if !target_capturable(game, target) || !selection_can_capture(game, sel) {
        return false;
    }
    let Some((owner, pos, wall_low_hp)) = capture_subject(game, target) else {
        return false;
    };
    // Дострелянная стена скан пропускает — захват ей ничто не блокирует.
    wall_low_hp || capture_unprotected(game, owner, pos, fow)
}

/// Ветки 10-12 дерева на УЖЕ найденном враге под курсором
/// (`doupdatecursor.inc:65-75`): захват — выше атаки, а враг, которого не
/// умеем ни бить, ни забрать, уходит в `crDefault`.
///
/// `crDefault` в конце — не заглушка: объект под курсором у оригинала ОДИН, и
/// ветки крестьянина (13-15) на чужом объекте не срабатывают (`:78`, `:90`).
fn enemy_cursor(
    game: &Game,
    sel: &[sim::UnitId],
    target: sim::Target,
    can_attack: bool,
    fow: &crate::fow::FowRes,
) -> &'static str {
    if capture_possible(game, sel, target, fow) {
        return if can_attack {
            CR_CAPTURE_ATTACK
        } else {
            CR_CAPTURE
        };
    }
    if can_attack {
        CR_ATTACK
    } else {
        CR_DEFAULT
    }
}

fn target_cursor(
    game: &Game,
    sel: &SelRes,
    side: u8,
    fow: &crate::fow::FowRes,
    target: orders::WorldTarget,
) -> &'static str {
    match target {
        orders::WorldTarget::Enemy { target, can_attack } => {
            enemy_cursor(game, &sel.current, target, can_attack, fow)
        }
        orders::WorldTarget::Work(hover) => peasant_cursor(game, side, hover),
        orders::WorldTarget::Board(_) => CR_GO_INSIDE,
        orders::WorldTarget::None => CR_DEFAULT,
    }
}

/// Ветки 13-15 дерева `DoUpdateCursor` по УЖЕ ВЫБРАННОМУ объекту под курсором
/// (для стройки и добычи нужен крестьянин).
///
/// Ветка 13 (`:78-86`) — добыча по виду ресурса; сам гейт «клетка ресурса не
/// занята» (`GetMapCollisionTag = 0`, `:80`) уже отработал в
/// [`orders::WorldPick`], поэтому здание, построенное поверх леса, сюда
/// узлом не доедет: над ним считаются ветки 14-15, а не топор.
/// Ветка 14 (`:89-94`) — свой недострой (и свой ранен) → `crConstruct`.
/// Ветка 15 (`:96-97`) — своя шахта с местом → `crGoInside`; предикат ТОТ ЖЕ,
/// что у ПКМ-приказа ([`orders::WorldTarget::command`]): вместимость считает ядро
/// и кладёт во взгляд ([`BuildingView::absorb_free`]), а «в шахту только
/// крестьян» — `_unit_CanGoInside` (`unit.script:10048-10055`).
fn peasant_cursor(game: &Game, side: u8, hover: orders::Hover) -> &'static str {
    if let Some(n) = hover.node.and_then(|id| game.nodes.get(id.index as usize)) {
        return match n.kind {
            0 => CR_GAIN_FOOD,
            1 => CR_GAIN_WOOD,
            2 => CR_GAIN_STONE,
            _ => CR_DEFAULT,
        };
    }
    match orders::peasant_action(&game.buildings, hover, side) {
        Some((_, orders::PeasantAction::Build | orders::PeasantAction::Repair)) => CR_CONSTRUCT,
        Some((_, orders::PeasantAction::GoInside)) => CR_GO_INSIDE,
        None => CR_DEFAULT,
    }
}

/// Смена курсора под целью каждый кадр (аналог DoUpdateCursor из DoProgress).
#[allow(clippy::too_many_arguments)]
pub fn update(
    mut commands: Commands,
    windows: Query<(Entity, &Window), With<PrimaryWindow>>,
    endgame_close: Query<&Interaction, With<crate::endgame::EndgameClose>>,
    cam: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    hover: Res<crate::resbar::UiHover>,
    panel: Res<crate::unitpanel::PanelRes>,
    pause: Res<crate::pause::PauseRes>,
    loading: Res<crate::loading::LoadingRes>,
    game: Res<Game>,
    sel: Res<SelRes>,
    fow: Res<crate::fow::FowRes>,
    modes: Res<crate::input::OrderModes>,
    picks: ScenePicks,
    mut set: ResMut<CursorSet>,
    pointer: Option<Res<crate::pointer::PointerAvailability>>,
    buttons: Res<ButtonInput<MouseButton>>,
) {
    if set.by_name.is_empty() {
        // Раньше здесь стоял молчаливый `return`, и «курсоры не меняются»
        // выглядело багом дерева выбора, хотя набора просто не было.
        if !set.empty_warned {
            set.empty_warned = true;
            warn!("курсоры: набор пуст — контекстных курсоров не будет");
        }
        return;
    }
    let Ok((win_entity, window)) = windows.single() else {
        return;
    };
    let cursor = window.cursor_position();

    // Дерево DoUpdateCursor сверху вниз, первая сработавшая ветка выигрывает.
    let name: &str = 'pick: {
        if !window.focused || pointer.as_ref().is_some_and(|p| !p.allowed()) {
            break 'pick CR_DEFAULT;
        }
        // Долгая операция перебивает ВСЁ: `_gui_ProcessProgressBar` ставит
        // `crWait` дважды — до и после прокачки сообщений (`gui.script:2493`,
        // `:2497`), то есть пока экран загрузки на экране, другого курсора не
        // бывает. Ветка стоит первой по той же причине, по какой у оригинала
        // она стоит вне дерева `DoUpdateCursor` вообще.
        if loading.shown {
            break 'pick CR_WAIT;
        }
        // gui.script:411-418,429-433, cursors.lib:107-108 (Index=2).
        if endgame_close.iter().any(|it| *it != Interaction::None) {
            break 'pick "crPress";
        }
        let edge = crate::camera::window_edge(window, pointer.as_deref());
        if crate::camera::edge_active(edge, &hover, &pause, &buttons) {
            if let Some(scroll) = edge_cursor(edge) {
                break 'pick scroll;
            }
        }
        // Над GUI (панели HUD) — контекстных курсоров нет.
        if hover.over || pause.open || hover.modal || hover.modal_mouse {
            break 'pick CR_DEFAULT;
        }
        // Взят призрак постройки → crConstruct.
        if panel.placing.is_some() || panel.wall.is_some() {
            break 'pick CR_CONSTRUCT;
        }
        let Some(side) = game.play_side() else {
            break 'pick CR_DEFAULT;
        };
        // Ветка 4 (:18–22) проверяет подвижность только для A.
        // При одних зданиях эта ветка оставляет обычный курсор.
        if modes.attack {
            if sel.current.is_empty() {
                break 'pick CR_DEFAULT;
            }
            break 'pick CR_ATTACK;
        }
        // Ветка 6 дерева (`:27-28`): режим обстрела точки. Стоит ВЫШЕ охраны
        // (`:30`) и не спрашивает ничего — ни цели под курсором, ни состава
        // выделения: гейт отработал на входе в режим
        // (`UnitsListCanAttackPoint`, onshortcut.inc:317), включая башни.
        if modes.attack_point {
            break 'pick CR_ARTILLERY;
        }
        if sel.current.is_empty() {
            break 'pick CR_DEFAULT;
        }
        let Ok((camera, cam_tf)) = cam.single() else {
            break 'pick CR_DEFAULT;
        };
        let Some(c) = cursor else {
            break 'pick CR_DEFAULT;
        };
        let Some(ray) = game.terrain.ray(camera, cam_tf, c) else {
            break 'pick CR_DEFAULT;
        };
        // Цель под курсором — сперва лучом по коробкам объектов (эквивалент
        // `GameObjectRayCastMouseRay` + `GetGameObjectRayCastAABBByHandle`), и
        // только потом по точке на земле. Луч тот же, что уедет в приказ.
        if modes.guard {
            let pick = picks.along(ray, &fow.fow, &game.buildings, |owner, x, y| {
                fow.shows(owner, x, y)
            });
            break 'pick guard_cursor(&game, side, ray, &fow, &pick);
        }
        let target = picks.target(&game, &sel.current, side, ray, &fow);
        target_cursor(&game, &sel, side, &fow, target)
    };

    if set.current.as_deref() == Some(name) {
        return; // курсор не менялся — не трогаем окно
    }
    if let Some(icon) = set.icon(name) {
        commands.entity(win_entity).insert(icon);
        set.current = Some(name.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::game::CaptureFlags;
    use client::logic::{KillMasks, KillTable};

    fn test_enemy_cursor(
        game: &Game,
        sel: &[sim::UnitId],
        target: sim::Target,
        fow: &crate::fow::FowRes,
    ) -> &'static str {
        let can_attack =
            orders::selection_can_attack(sel, &game.units, &game.buildings, target, &game.kill);
        enemy_cursor(game, sel, target, can_attack, fow)
    }

    // Классы сцены захвата: 0 — пехота, 1 — пушка, 2 — крестьянин ukr/sco,
    // 3 — крестьянин обычный (его ЗАБИРАЮТ).
    const INFANTRY: u16 = 0;
    const CANNON: u16 = 1;
    const PEASANT_UKR: u16 = 2;
    const PEASANT: u16 = 3;

    fn unit(index: u32, owner: u8, class: u16, x: f32, y: f32) -> client::logic::UnitView {
        client::logic::UnitView {
            naval: Default::default(),
            facing: (0.0, -1.0),
            id: sim::UnitId {
                index,
                generation: 0,
            },
            alive: true,
            owner,
            class,
            squad: None,
            stand_ground: false,
            search_enemy: true,
            x,
            y,
            radius: 0.2,
            pick_box: client::logic::pick::HitBox::UNIT,
            hp_frac: 1.0,
            ranged: false,
            cooldown: 0,
            strike_seq: 0,
            attack_state: None,
            clip_ticks: 0,
            clip_after_strike: false,
            prev_weapon_tag: None,
            weapon_ready: false,
            hidden: false,
            birth: false,
            stance: sim::Stance::Normal,
            guarding: false,
            direct_attack: false,
            walking: false,
            carry: sim::Carry::NONE,
            weapon_slot: 0,
            work: client::logic::WorkKind::None,
            work_beat: 0,
            work_face: None,
            idle: false,
        }
    }

    /// Сцена: сторона 0 — мы, сторона 1 — враг. `body = 1`, `iron = 2`:
    /// пехота и крестьянин бьют `body`, пушку (`iron`) не берёт никто —
    /// ровно как в оригинале (`capture-ally-army.md` §3.1).
    fn scene(units: Vec<client::logic::UnitView>) -> Game {
        let mut game = Game::new();
        game.teams = vec![0, 1];
        game.units = units;
        game.kill = KillTable {
            units: vec![
                KillMasks {
                    priest: false,
                    kill: 1,
                    mmask: 1,
                }, // пехота
                KillMasks {
                    priest: false,
                    kill: 0,
                    mmask: 2,
                }, // пушка — железо, ранить нечем
                KillMasks {
                    priest: false,
                    kill: 1,
                    mmask: 1,
                }, // крестьянин ukr/sco
                KillMasks {
                    priest: false,
                    kill: 1,
                    mmask: 1,
                }, // крестьянин обычный
            ],
            buildings: Vec::new(),
        };
        game.capture = CaptureFlags {
            //                     пехота  пушка  ukr    обычный
            unit_capturable: vec![false, true, false, true],
            unit_can_capture: vec![true, false, false, false],
            unit_protector: vec![true, false, true, false],
            building_capturable: Vec::new(),
            building_wall: Vec::new(),
        };
        game
    }

    fn uid(index: u32) -> sim::UnitId {
        sim::UnitId {
            index,
            generation: 0,
        }
    }

    /// Узел ресурса для сцен «здание поверх леса».
    fn node(index: u32, kind: u8, x: f32, y: f32, blocked: bool) -> client::logic::NodeView {
        client::logic::NodeView {
            id: sim::NodeId {
                index,
                generation: 0,
            },
            alive: true,
            kind,
            art: 0,
            x,
            y,
            deposit: false,
            raised: true,
            field: None,
            hits: 1,
            stump: false,
            blocked,
        }
    }

    fn building(
        index: u32,
        owner: u8,
        built: bool,
        cx: f32,
        cy: f32,
    ) -> client::logic::BuildingView {
        client::logic::BuildingView {
            id: sim::BuildingId {
                index,
                generation: 0,
            },
            alive: true,
            owner,
            class: 0,
            x: cx,
            y: cy,
            min_x: cx - 1.0,
            min_y: cy - 1.0,
            max_x: cx + 1.0,
            max_y: cy + 1.0,
            hp: 1000,
            maxhp: 1000,
            built,
            progress: 0.1,
            variation: 0,
            rally: (cx, cy),
            rally_set: false,
            can_rally: false,
            inside: Vec::new(),
            absorb_free: false,
            is_wall: false,
            gate_pick_box: None,
            pick_box: None,
        }
    }

    /// Курсор по сцене: пик по мешам задаётся руками, точка на земле — тоже.
    fn hover_cursor(
        game: &Game,
        mesh_node: Option<sim::NodeId>,
        mesh_building: Option<sim::BuildingId>,
        at: (f32, f32),
    ) -> &'static str {
        let fow = client::logic::fow::Fow::default();
        let hover = orders::hover_target(
            &game.nodes,
            &game.buildings,
            mesh_node,
            mesh_building,
            client::logic::pick::Ray::vertical(at),
            &fow,
        );
        peasant_cursor(game, 0, hover)
    }

    /// Ветка 13 в чистом виде: лес без здания — топор.
    #[test]
    fn forest_without_a_building_keeps_the_axe() {
        let mut game = scene(Vec::new());
        game.nodes = vec![node(0, 1, 10.0, 10.0, false)];
        assert_eq!(hover_cursor(&game, None, None, (10.0, 10.0)), CR_GAIN_WOOD);
    }

    /// БАГ ВЛАДЕЛЬЦА 1: здание поставлено НА клетку леса. Гейт
    /// `GetMapCollisionTag(res.x, res.z, True) = 0` (`doupdatecursor.inc:80`)
    /// снимает ресурс целиком — топора над зданием не бывает.
    #[test]
    fn a_building_on_the_forest_cell_kills_the_axe() {
        let mut game = scene(Vec::new());
        game.nodes = vec![node(0, 1, 10.0, 10.0, true)];
        game.buildings = vec![building(0, 0, true, 10.0, 10.0)];
        assert_eq!(hover_cursor(&game, None, None, (10.0, 10.0)), CR_DEFAULT);
    }

    /// И обратное: здание снесли, тег клетки снова 0 — топор вернулся.
    #[test]
    fn a_demolished_building_gives_the_axe_back() {
        let mut game = scene(Vec::new());
        game.nodes = vec![node(0, 1, 10.0, 10.0, true)];
        game.buildings = vec![building(0, 0, true, 10.0, 10.0)];
        assert_eq!(hover_cursor(&game, None, None, (10.0, 10.0)), CR_DEFAULT);
        // Снос: `Map::add_occupancy` — счётчик, тег полуклетки вернулся в 0.
        game.nodes[0].blocked = false;
        game.buildings[0].alive = false;
        assert_eq!(hover_cursor(&game, None, None, (10.0, 10.0)), CR_GAIN_WOOD);
    }

    /// Вторая половина того же бага: лес НЕ под зданием, а за ним. Луч взял
    /// здание, значит объект под курсором — здание, и запасной круг по земле
    /// (она для мыши на крыше лежит в 1.6·h тайла ЗА зданием) не спрашивается.
    #[test]
    fn a_building_hit_by_the_ray_beats_the_forest_behind_it() {
        let mut game = scene(Vec::new());
        // Дерево ровно в точке, куда уходит луч сквозь крышу.
        game.nodes = vec![node(0, 1, 13.0, 13.0, false)];
        game.buildings = vec![building(0, 0, false, 10.0, 10.0)];
        let b = game.buildings[0].id;
        assert_eq!(
            hover_cursor(&game, None, Some(b), (13.0, 13.0)),
            CR_CONSTRUCT,
            "свой недострой под лучом — ветка 14, а не топор по лесу за ним"
        );
        // Достроенное здание без места внутри — ветка 16, `crDefault`.
        game.buildings[0].built = true;
        assert_eq!(hover_cursor(&game, None, Some(b), (13.0, 13.0)), CR_DEFAULT);
    }

    #[test]
    fn mine_cursor_prefers_repair_and_requires_a_physical_slot() {
        let mut game = scene(Vec::new());
        game.buildings = vec![building(0, 0, true, 10.0, 10.0)];
        let cursor = |g: &Game| hover_cursor(g, None, Some(g.buildings[0].id), (10.0, 10.0));
        assert_eq!(cursor(&game), CR_DEFAULT);
        game.buildings[0].absorb_free = true;
        assert_eq!(cursor(&game), CR_GO_INSIDE);
        game.buildings[0].hp -= 1;
        assert_eq!(cursor(&game), CR_CONSTRUCT);
        game.buildings[0].owner = 1;
        assert_eq!(cursor(&game), CR_DEFAULT);
    }

    /// Луч взял само дерево — топор, даже если здание рядом.
    #[test]
    fn the_ray_on_a_tree_still_gives_the_axe() {
        let mut game = scene(Vec::new());
        game.nodes = vec![node(0, 1, 13.0, 13.0, false)];
        game.buildings = vec![building(0, 0, true, 10.0, 10.0)];
        let n = game.nodes[0].id;
        assert_eq!(
            hover_cursor(&game, Some(n), None, (13.0, 13.0)),
            CR_GAIN_WOOD
        );
        // Но накрытое зданием дерево не годится и по лучу (`control.script:204`).
        game.nodes[0].blocked = true;
        assert_eq!(hover_cursor(&game, Some(n), None, (13.0, 13.0)), CR_DEFAULT);
    }

    /// Луч мыши под наклоном камеры: глаз в [`crate::camera::PITCH`] над
    /// точкой на земле, как его строит `cursors::update` и `input`.
    fn mouse_ray(at: (f32, f32)) -> client::logic::pick::Ray {
        let h = 58.0; // высота камеры в дальнем зуме, тайлы
        let back = h / crate::camera::PITCH.tan();
        client::logic::pick::Ray {
            eye: (at.0, h, at.1 - back),
            ground: (at.0, 0.0, at.1),
        }
    }

    #[test]
    fn store_foundation_uses_author_box_without_mesh_for_cursor_and_build() {
        use bevy::ecs::system::SystemState;
        use client::logic::pick::{store_pick_box, Ray};

        let mut ecs = World::new();
        let mut state = SystemState::<ScenePicks>::new(&mut ecs);
        let mut game = scene(vec![unit(0, 0, 3, 249.0, 241.75)]);
        game.peasants = vec![false, false, false, true];
        // tursto №22, якорь (502,483): занятые клетки начинаются в x=251.5.
        let mut store = building(0, 0, false, 251.25, 241.75);
        store.id.generation = 4;
        store.hp = 10;
        store.maxhp = 10000;
        store.progress = 0.001;
        store.min_x = 251.5;
        store.max_x = 253.0;
        store.min_y = 240.5;
        store.max_y = 242.5;
        let id = store.id;
        let fow = client::logic::fow::Fow::default();
        let selected = [uid(0)];
        for height in [0.0, 3.0] {
            store.pick_box = store_pick_box("tursto");
            // pump получает первый снимок раньше, чем setup_field построит рельеф.
            game.terrain = crate::camera::Terrain::default();
            game.buildings = vec![store.clone()];
            game.terrain.raise_building_pick_boxes(&mut game.buildings);
            let mut map = sim::Map::open(256, 256);
            for z in 241..=243 {
                for x in 250..=252 {
                    map.set_height(x, z, sim::Fx::from_num(height));
                }
            }
            let hf = std::sync::Arc::new(crate::render::water::HeightField::from_map(&map));
            let terrain = crate::camera::Terrain::new(hf.clone(), hf.range());
            terrain.raise_building_pick_boxes(&mut game.buildings);
            game.terrain = terrain;
            for x in [250.8458, 250.884, 251.133, 251.25] {
                let ray = Ray {
                    eye: (
                        x,
                        58.0 + height,
                        241.6995 + crate::camera::ground_offset(58.0),
                    ),
                    ground: (x, game.terrain.height(x, 241.6995), 241.6995),
                };
                assert!(!store.contains((x, 241.6995)));
                if height != 0.0 {
                    assert!(!store.pick_box.unwrap().hits(ray, (store.x, store.y)));
                }
                let pick = state
                    .get(&ecs)
                    .unwrap()
                    .along(ray, &fow, &game.buildings, |_, _, _| true);
                assert_eq!(pick.building(), Some(id));
                let hover = orders::hover_target(
                    &[],
                    &game.buildings,
                    pick.node(),
                    pick.building(),
                    ray,
                    &fow,
                );
                assert_eq!(peasant_cursor(&game, 0, hover), CR_CONSTRUCT);
                let mut attack = false;
                let radius = orders::begin_peasant_gesture(&game.buildings, hover, 0, &mut attack);
                let cmd =
                    orders::release_brush(&selected, (x, 241.6995), attack, radius, false, || {
                        orders::rmb_world_command(
                            &selected,
                            &game.units,
                            &game.buildings,
                            &[],
                            &game.teams,
                            0,
                            ray,
                            false,
                            &fow,
                            &game.kill,
                            &game.peasants,
                            pick.node(),
                            pick.building(),
                        )
                    });
                assert!(matches!(cmd, Some(sim::Command::Build { target, .. }) if target == id));
            }
            // Следующий снимок опять содержит локальные коробки, сдвиг не накапливается.
            let first_box = game.buildings[0].pick_box;
            game.buildings = vec![store.clone()];
            game.terrain.raise_building_pick_boxes(&mut game.buildings);
            assert_eq!(game.buildings[0].pick_box, first_box);
        }
        // Даже внутри прямоугольника занятости луч может пройти мимо корпуса.
        let ray = Ray {
            eye: (252.99, 60.0, 242.49),
            ground: (252.99, 3.0, 242.49),
        };
        let pick = state
            .get(&ecs)
            .unwrap()
            .along(ray, &fow, &game.buildings, |_, _, _| true);
        assert_eq!(pick.building(), None);
        let hover = orders::hover_target(&[], &game.buildings, None, None, ray, &fow);
        assert_eq!(hover.building, None);
    }

    #[test]
    fn scene_targets_compare_all_resources_before_depth() {
        use bevy::ecs::system::SystemState;
        use client::logic::pick::{HitBox, Ray};

        let mut ecs = World::new();
        let mut state = SystemState::<ScenePicks>::new(&mut ecs);
        let mut game = scene(vec![unit(0, 0, PEASANT, 8., 8.)]);
        game.peasants = vec![false, false, false, true];
        game.nodes = vec![
            node(0, 1, 10., 10., false),
            node(1, 0, 10., 10., false),
            node(2, 2, 10., 10., false),
        ];
        let fow = crate::fow::FowRes::default();
        let pick = |ecs: &World, game: &Game, state: &mut SystemState<ScenePicks>| {
            state
                .get(ecs)
                .unwrap()
                .target(game, &[uid(0)], 0, Ray::vertical((10., 10.)), &fow)
        };
        for (n, box_) in game
            .nodes
            .iter()
            .zip([HitBox::ENV, HitBox::ENV_FIELD, HitBox::ENV_STONES])
        {
            ecs.spawn((
                EnvNodeRef(n.id),
                GlobalTransform::from_xyz(10., 0., 10.),
                EnvPickBox(box_),
                InheritedVisibility::VISIBLE,
            ));
        }
        let gather = |id| {
            orders::WorldTarget::Work(orders::Hover {
                node: Some(id),
                building: None,
            })
        };
        assert_eq!(pick(&ecs, &game, &mut state), gather(game.nodes[2].id));
        game.nodes[2].blocked = true;
        assert_eq!(pick(&ecs, &game, &mut state), gather(game.nodes[1].id));
        game.nodes[1].raised = false;
        assert_eq!(pick(&ecs, &game, &mut state), gather(game.nodes[0].id));
        game.nodes[0].blocked = true;
        assert_eq!(pick(&ecs, &game, &mut state), orders::WorldTarget::None);
    }

    #[test]
    fn fog_hidden_building_does_not_mask_visible_mesh_pick() {
        use bevy::ecs::system::SystemState;

        let mut world = World::new();
        let visible_id = sim::BuildingId {
            index: 0,
            generation: 0,
        };
        let hidden_id = sim::BuildingId {
            index: 1,
            generation: 0,
        };
        let mut fow = client::logic::fow::Fow::new(64.0, 64.0);
        fow.recompute([client::logic::fow::Source {
            x: 10.0,
            y: 10.0,
            dov: 1,
        }]);
        let ray = client::logic::pick::Ray::vertical((12.02, 10.0));
        let mut buildings = [
            building(0, 1, true, 11.9, 10.0),
            building(1, 1, false, 12.05, 10.0),
        ];
        let bounds = |height| {
            Aabb::from_min_max(Vec3::new(-0.25, 0.0, -0.25), Vec3::new(0.25, height, 0.25))
        };
        world.spawn((
            BuildingRef(visible_id),
            GlobalTransform::from_xyz(11.9, 0.0, 10.0),
            bounds(1.0),
            InheritedVisibility::VISIBLE,
        ));
        let mut state = SystemState::<ScenePicks>::new(&mut world);
        assert_eq!(
            state
                .get(&world)
                .unwrap()
                .along(ray, &fow, &buildings, |_, x, y| fow.is_visible(x, y))
                .building(),
            Some(visible_id)
        );
        world.spawn((
            BuildingRef(hidden_id),
            GlobalTransform::from_xyz(12.05, 0.0, 10.0),
            bounds(2.0),
            InheritedVisibility::VISIBLE,
        ));
        assert_eq!(
            state
                .get(&world)
                .unwrap()
                .along(ray, &fow, &buildings, |_, x, y| fow.is_visible(x, y))
                .building(),
            Some(visible_id)
        );
        // Свои и союзные недострои видны даже вне LOS.
        let eyes = client::logic::fow::eyes_of(&[1, 2, 1], 0);
        for owner in [0, 2] {
            buildings[1].owner = owner;
            assert_eq!(
                state
                    .get(&world)
                    .unwrap()
                    .along(ray, &fow, &buildings, |owner, x, y| eyes.contains(&owner)
                        || fow.is_visible(x, y))
                    .building(),
                Some(hidden_id)
            );
        }
        fow.set_enabled(false);
        assert_eq!(
            state
                .get(&world)
                .unwrap()
                .along(ray, &fow, &buildings, |_, x, y| fow.is_visible(x, y))
                .building(),
            Some(hidden_id)
        );
    }

    /// Пик по коробкам объектов — тот же вызов, что делает [`pick_meshes`]:
    /// луч против `.prop`-коробки, стоящей в точке узла.
    fn ray_node(
        nodes: &[client::logic::NodeView],
        ray: client::logic::pick::Ray,
        box_: client::logic::pick::HitBox,
    ) -> Option<sim::NodeId> {
        let mut best: Option<(f32, sim::NodeId)> = None;
        for n in nodes {
            if let Some(t) = client::logic::pick::ray_box_t(ray, (n.x, n.y), box_.min, box_.max) {
                if best.is_none_or(|(bt, _)| t < bt) {
                    best = Some((t, n.id));
                }
            }
        }
        best.map(|(_, id)| id)
    }

    /// БАГ ВЛАДЕЛЬЦА 3: «область, где курсор превращается в топор, не
    /// совпадает с областью, где крестьяне реально начинают добывать».
    ///
    /// Область у курсора и у приказа обязана быть ОДНА, и обе — коробка
    /// объекта из `.prop` (`refenv.prop:83-92`: столбик ±0.5 тайла в плане,
    /// высотой 2.1), а НЕ габарит меша: у сосны крона вчетверо выше, и по ней
    /// топор загорался над травой в восьми тайлах от ствола.
    #[test]
    fn axe_area_and_gather_area_are_one_and_come_from_the_prop_box() {
        let mut game = scene(vec![unit(0, 0, PEASANT, 10.0, 20.0)]);
        game.nodes = vec![node(0, 1, 10.0, 10.0, false)];
        let fow = client::logic::fow::Fow::default();
        let sel = vec![uid(0)];
        let peasants = vec![false, false, false, true];
        let box_ = client::logic::pick::HitBox::ENV;

        // Луч уходит вниз-вперёд, поэтому «сквозь» коробку он смотрит в
        // сторону БОЛЬШЕГО y: высота луча над землёй в точке ствола равна
        // (dy)·tg(32°), и коробка кончается на 2.0 тайла.
        let reach = box_.max.1 / crate::camera::PITCH.tan() + box_.max.2;
        let mut axe_points = 0;
        for i in -30..=60 {
            for j in -20..=20 {
                let at = (10.0 + j as f32 * 0.1, 10.0 + i as f32 * 0.2);
                let ray = mouse_ray(at);
                let mesh_node = ray_node(&game.nodes, ray, box_);
                let cursor = hover_cursor(&game, mesh_node, None, at);
                let cmd = orders::rmb_world_command(
                    &sel,
                    &game.units,
                    &game.buildings,
                    &game.nodes,
                    &game.teams,
                    0,
                    ray,
                    false,
                    &fow,
                    &game.kill,
                    &peasants,
                    mesh_node,
                    None,
                );
                let axe = cursor == CR_GAIN_WOOD;
                let gather = matches!(cmd, Some(sim::Command::Gather { .. }));
                assert_eq!(
                    axe, gather,
                    "точка {at:?}: курсор {cursor}, приказ {cmd:?} — области разошлись"
                );
                if axe {
                    axe_points += 1;
                    assert!(
                        (at.0 - 10.0).abs() <= box_.max.0 + 0.05,
                        "топор в {at:?} шире коробки .prop по x"
                    );
                    assert!(
                        at.1 >= 10.0 + box_.min.2 - 0.05 && at.1 <= 10.0 + reach + 0.05,
                        "топор в {at:?} длиннее коробки .prop по глубине ({reach:.2})"
                    );
                }
            }
        }
        assert!(axe_points > 0, "область топора не нашлась вовсе");
        // Прежний пик по МЕШУ давал топор и здесь: крона сосны поднимается
        // на четыре с лишним тайла, значит луч цеплял её в шести тайлах за
        // стволом. Теперь — трава.
        let far = (10.0, 16.0);
        let far_ray = mouse_ray(far);
        assert!(
            ray_node(&game.nodes, far_ray, box_).is_none(),
            "коробка .prop не должна доставать за {} тайла",
            reach
        );
        assert_eq!(hover_cursor(&game, None, None, far), CR_DEFAULT);
    }

    /// Порядок веток дерева `DoUpdateCursor` (`:15-51`): призрак постройки →
    /// режим атаки по земле → ОБСТРЕЛ МЕСТНОСТИ → охрана → «что под курсором».
    /// Проверка структурная — само дерево живёт внутри системы Bevy, а порядок
    /// в нём и есть перенос.
    #[test]
    fn artillery_branch_sits_between_attack_and_guard() {
        let src = include_str!("cursors.rs");
        let body = src
            .split("pub fn update(")
            .nth(1)
            .expect("система курсора")
            .split("\n}\n")
            .next()
            .expect("система закрыта");
        let attack = body.find("if modes.attack {").expect("ветка 4");
        let art = body.find("if modes.attack_point {").expect("ветка 6");
        let guard = body.find("if modes.guard {").expect("ветка 7");
        assert!(attack < art && art < guard, "порядок doupdatecursor.inc");
        assert!(
            body[art..guard].contains("CR_ARTILLERY"),
            "ветка 6 отдаёт именно crArtillery (:27-28)"
        );
        assert_eq!(CR_ARTILLERY, "crArtillery", "имя из cursors.lib:214");
        // Мёртвая ветка `crAttackPoint` (`:47-48`) не переносится: условие
        // уже съедено веткой 6, и курсора с таким именем в cursors.lib нет —
        // ветка `modes.attack_point` в дереве обязана быть РОВНО одна.
        assert_eq!(
            body.matches("if modes.attack_point {").count(),
            1,
            "второй ветки режима (мёртвый crAttackPoint) быть не должно"
        );
    }

    #[test]
    fn building_cursor_follows_the_point_mode_gate_and_cancel() {
        use crate::input::OrderModes;

        let mut game = scene(Vec::new());
        game.side = Some(0);
        game.buildings = vec![building(0, 0, true, 10.0, 10.0)];
        let mut sel = SelRes::default();
        sel.buildings.push(game.buildings[0].id);
        let mut set = CursorSet::default();
        for name in [CR_DEFAULT, CR_ATTACK, CR_ARTILLERY] {
            set.by_name.insert(name.into(), CursorIcon::default());
        }
        let mut app = App::new();
        app.insert_resource(game)
            .insert_resource(sel)
            .insert_resource(set)
            .init_resource::<crate::resbar::UiHover>()
            .init_resource::<crate::unitpanel::PanelRes>()
            .init_resource::<crate::pause::PauseRes>()
            .init_resource::<crate::loading::LoadingRes>()
            .init_resource::<crate::fow::FowRes>()
            .init_resource::<OrderModes>()
            .init_resource::<ButtonInput<MouseButton>>()
            .add_systems(Update, update);
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        let check = |app: &mut App, expected: &str| {
            app.update();
            assert_eq!(
                app.world().resource::<CursorSet>().current.as_deref(),
                Some(expected)
            );
        };

        // На складе R не взводится, на башне доступна та же ветка, что у пушек.
        for (artillery, expected) in [(false, CR_DEFAULT), (true, CR_ARTILLERY)] {
            let can = client::logic::hotkeys::can_attack_point_buildings(
                &app.world().resource::<SelRes>().buildings,
                &app.world().resource::<Game>().buildings,
                |_| artillery,
            );
            app.world_mut().resource_mut::<OrderModes>().attack_point = can;
            check(&mut app, expected);
        }
        app.world_mut().resource_mut::<OrderModes>().cancel();
        check(&mut app, CR_DEFAULT);
        app.world_mut().resource_mut::<OrderModes>().attack = true;
        check(&mut app, CR_DEFAULT);
    }

    /// Ветка 11: вражескую пушку ранить нечем, значит `crCapture`, а не
    /// `crAttack` — и по ней ПКМ выдаёт Move «идти забирать».
    #[test]
    fn cannon_of_the_enemy_gets_the_capture_cursor() {
        let game = scene(vec![
            unit(0, 0, INFANTRY, 10.0, 10.0),
            unit(1, 1, CANNON, 11.0, 10.0),
        ]);
        assert_eq!(
            test_enemy_cursor(
                &game,
                &[uid(0)],
                sim::Target::Unit(uid(1)),
                &crate::fow::FowRes::default()
            ),
            CR_CAPTURE
        );
    }

    #[test]
    fn fog_hidden_protector_does_not_change_capture_cursor() {
        let mut game = scene(vec![
            unit(0, 0, INFANTRY, 8.0, 10.0),
            unit(1, 1, CANNON, 9.0, 10.0),
        ]);
        let mut fow = crate::fow::FowRes::default();
        fow.fow = client::logic::fow::Fow::new(64.0, 64.0);
        fow.fow.recompute([client::logic::fow::Source {
            x: 8.0,
            y: 10.0,
            dov: 1,
        }]);
        let target = sim::Target::Unit(uid(1));
        assert!(fow.shows(1, 9.0, 10.0));
        assert!(!fow.shows(1, 10.5, 10.0));
        assert_eq!(
            test_enemy_cursor(&game, &[uid(0)], target, &fow),
            CR_CAPTURE
        );
        game.units.push(unit(2, 1, INFANTRY, 10.5, 10.0));
        assert_eq!(
            test_enemy_cursor(&game, &[uid(0)], target, &fow),
            CR_CAPTURE
        );
        fow.fow.set_enabled(false);
        assert_eq!(
            test_enemy_cursor(&game, &[uid(0)], target, &fow),
            CR_DEFAULT
        );
    }

    #[test]
    fn fog_hidden_owned_building_does_not_enable_protection() {
        let mut game = scene(vec![
            unit(0, 0, INFANTRY, 8.0, 10.0),
            unit(1, 1, CANNON, 9.0, 10.0),
            unit(2, 2, INFANTRY, 13.0, 10.0),
        ]);
        game.teams = vec![0, 1, 1];
        let mut fow = crate::fow::FowRes::default();
        fow.fow = client::logic::fow::Fow::new(64.0, 64.0);
        fow.fow.recompute([
            client::logic::fow::Source {
                x: 8.0,
                y: 10.0,
                dov: 1,
            },
            client::logic::fow::Source {
                x: 12.0,
                y: 10.0,
                dov: 1,
            },
        ]);
        assert!(fow.shows(2, 13.0, 10.0));
        assert!(!fow.shows(1, 14.5, 10.0));
        let target = sim::Target::Unit(uid(1));
        assert_eq!(
            test_enemy_cursor(&game, &[uid(0)], target, &fow),
            CR_CAPTURE
        );
        game.buildings.push(building(0, 1, true, 14.5, 10.0));
        assert_eq!(
            test_enemy_cursor(&game, &[uid(0)], target, &fow),
            CR_CAPTURE
        );
        fow.fow.set_enabled(false);
        assert_eq!(
            test_enemy_cursor(&game, &[uid(0)], target, &fow),
            CR_DEFAULT
        );
    }

    /// Ветка 10: вражеского крестьянина и забрать можно, и убить.
    #[test]
    fn enemy_peasant_gets_capture_attack() {
        let game = scene(vec![
            unit(0, 0, INFANTRY, 10.0, 10.0),
            unit(1, 1, PEASANT, 11.0, 10.0),
        ]);
        assert_eq!(
            test_enemy_cursor(
                &game,
                &[uid(0)],
                sim::Target::Unit(uid(1)),
                &crate::fow::FowRes::default()
            ),
            CR_CAPTURE_ATTACK
        );
    }

    /// ОТСТУПЛЕНИЕ `capture-cursor-only-capable`: выделены одни украинские
    /// крестьяне (`bcapture = False`, но `bcancapture = False` тоже) — в
    /// оригинале курсор захвата ПОКАЗАЛСЯ БЫ (`_unit_IsUnitsCanCapture` не
    /// спрашивает `bcancapture`, unit.script:9968), у нас нет.
    #[test]
    fn ukrainian_peasant_does_not_promise_capture() {
        let game = scene(vec![
            unit(0, 0, PEASANT_UKR, 10.0, 10.0),
            unit(1, 1, CANNON, 11.0, 10.0),
        ]);
        // Пушку крестьянин не ранит и забрать не может — курсор обычный.
        assert_eq!(
            test_enemy_cursor(
                &game,
                &[uid(0)],
                sim::Target::Unit(uid(1)),
                &crate::fow::FowRes::default()
            ),
            CR_DEFAULT
        );
        // А по вражескому крестьянину остаётся честная атака без обещания
        // захвата.
        let game = scene(vec![
            unit(0, 0, PEASANT_UKR, 10.0, 10.0),
            unit(1, 1, PEASANT, 11.0, 10.0),
        ]);
        assert_eq!(
            test_enemy_cursor(
                &game,
                &[uid(0)],
                sim::Target::Unit(uid(1)),
                &crate::fow::FowRes::default()
            ),
            CR_ATTACK
        );
    }

    /// `_unit_TestCapture`: защитник (`bprotector`) владельца рядом с целью
    /// снимает ветку захвата целиком.
    #[test]
    fn a_protector_near_the_target_cancels_the_capture_cursor() {
        let game = scene(vec![
            unit(0, 0, INFANTRY, 10.0, 10.0),
            unit(1, 1, CANNON, 11.0, 10.0),
            unit(2, 1, INFANTRY, 12.0, 10.0), // защитник пушки
        ]);
        assert_eq!(
            test_enemy_cursor(
                &game,
                &[uid(0)],
                sim::Target::Unit(uid(1)),
                &crate::fow::FowRes::default()
            ),
            CR_DEFAULT
        );
    }

    /// Окно защиты — 7x7 ЯЧЕЕК по 4 тайла: за его краем защитник не считается,
    /// а внутри дистанция не проверяется вовсе (unit.script:4741).
    #[test]
    fn protection_window_is_seven_scan_cells() {
        let near = scene(vec![
            unit(0, 0, INFANTRY, 10.0, 10.0),
            unit(1, 1, CANNON, 11.0, 10.0),
            unit(2, 1, INFANTRY, 11.0 + 4.0 * 3.0, 10.0), // та же строка ячеек, край окна
        ]);
        assert_eq!(
            test_enemy_cursor(
                &near,
                &[uid(0)],
                sim::Target::Unit(uid(1)),
                &crate::fow::FowRes::default()
            ),
            CR_DEFAULT
        );
        let far = scene(vec![
            unit(0, 0, INFANTRY, 10.0, 10.0),
            unit(1, 1, CANNON, 11.0, 10.0),
            unit(2, 1, INFANTRY, 11.0 + 4.0 * 5.0, 10.0), // за окном
        ]);
        assert_eq!(
            test_enemy_cursor(
                &far,
                &[uid(0)],
                sim::Target::Unit(uid(1)),
                &crate::fow::FowRes::default()
            ),
            CR_CAPTURE
        );
    }

    /// Гейт ячейки — маска ВЛАДЕЛЬЦА цели (unit.script:4748): союзник врага,
    /// стоящий в ячейке без единого объекта владельца, не защищает.
    #[test]
    fn ally_in_an_empty_cell_does_not_protect() {
        let mut game = scene(vec![
            unit(0, 0, INFANTRY, 10.0, 10.0),
            unit(1, 1, CANNON, 11.0, 10.0),
            unit(2, 2, INFANTRY, 19.0, 10.0), // союзник врага, соседняя ячейка
        ]);
        game.teams = vec![0, 1, 1]; // сторона 2 в команде врага
        assert_eq!(
            test_enemy_cursor(
                &game,
                &[uid(0)],
                sim::Target::Unit(uid(1)),
                &crate::fow::FowRes::default()
            ),
            CR_CAPTURE
        );
        // Тот же союзник, но в ячейке цели — защищает.
        game.units[2].x = 11.5;
        assert_eq!(
            test_enemy_cursor(
                &game,
                &[uid(0)],
                sim::Target::Unit(uid(1)),
                &crate::fow::FowRes::default()
            ),
            CR_DEFAULT
        );
    }

    /// Мёртвый слот выделения не даёт права на курсор захвата.
    #[test]
    fn dead_selection_slot_does_not_capture() {
        let mut game = scene(vec![
            unit(0, 0, INFANTRY, 10.0, 10.0),
            unit(1, 1, CANNON, 11.0, 10.0),
        ]);
        game.units[0].alive = false;
        assert_eq!(
            test_enemy_cursor(
                &game,
                &[uid(0)],
                sim::Target::Unit(uid(1)),
                &crate::fow::FowRes::default()
            ),
            CR_DEFAULT
        );
    }

    const LIB: &str = "\
section.begin\r
   Cursors : struct.begin\r
      [*] : struct.begin {refkey=.Cursors[0]}\r
         Name = crDefault\r
         Index = 1\r
         CurWidth = 32\r
         SpotX = 0\r
         SpotY = 0\r
         FileIcon = .\\data\\cursors\\textures\\bmp\\default.bmp\r
      struct.end\r
      [*] : struct.begin {refkey=.Cursors[0]}\r
         Name = crPress\r
         Index = 2\r
         SpotX = 0\r
         SpotY = 0\r
         //FileIcon = .\\data\\cursors\\textures\\bmp\\press.bmp\r
         FileIcon = .\\data\\cursors\\textures\\bmp\\default.bmp\r
      struct.end\r
      [*] : struct.begin {refkey=.Cursors[0]}\r
         Name = crAttack\r
         SpotX = 2\r
         SpotY = 3\r
         FileIcon = .\\data\\cursors\\textures\\bmp\\attack.bmp\r
      struct.end\r
      [*] : struct.begin {refkey=.Cursors[0]}\r
         Name = crScrollLeft\r
         FileIcon = .\\data\\cursors\\textures\\cur\\left.cur\r
      struct.end\r
   struct.end\r
section.end\r
";

    #[test]
    fn parses_names_files_and_spots() {
        let defs = parse_cursors_lib(LIB);
        assert_eq!(defs.len(), 4);
        assert_eq!(defs[0].name, "crDefault");
        assert!(defs[0].file.ends_with("default.bmp"));
        assert_eq!(defs[2].name, "crAttack");
        assert_eq!(defs[2].spot, (2, 3));
        // Закомментированный FileIcon пропущен — берётся настоящий.
        assert!(defs[1].file.ends_with("default.bmp"));
        // .cur без Spot — hotspot (0,0) в libе, реальный лежит в файле.
        assert_eq!(defs[3].name, "crScrollLeft");
        assert!(defs[3].file.ends_with("left.cur"));
    }

    #[test]
    fn edge_zones_prefer_corners() {
        let (w, h) = (800.0, 600.0);
        assert_eq!(
            edge_cursor(crate::camera::edge_dirs(Vec2::new(2.0, 300.0), w, h)),
            Some("crScrollLeft")
        );
        assert_eq!(
            edge_cursor(crate::camera::edge_dirs(Vec2::new(300.0, 2.0), w, h)),
            Some("crScrollTop")
        );
        // Угол 24×24 даёт диагональ, даже если только одна сторона в 8 px.
        assert_eq!(
            edge_cursor(crate::camera::edge_dirs(Vec2::new(3.0, 20.0), w, h)),
            Some("crScrollLeftTop")
        );
        assert_eq!(
            edge_cursor(crate::camera::edge_dirs(Vec2::new(w - 2.0, h - 2.0), w, h)),
            Some("crScrollRightBottom")
        );
        assert_eq!(
            edge_cursor(crate::camera::edge_dirs(Vec2::new(400.0, 300.0), w, h)),
            None
        );
    }

    #[test]
    fn edge_zones_physical_dpi_and_mirrored_boundaries() {
        use crate::{camera::window_edge, pointer::PointerAvailability};
        let pointer = PointerAvailability::fake_visibility(true, false);
        let mut window = Window {
            mode: bevy::window::WindowMode::BorderlessFullscreen(
                bevy::window::MonitorSelection::Current,
            ),
            resolution: (5120, 1440).into(),
            ..default()
        };
        for dpi in [1., 1.25, 1.5, 2.] {
            window.resolution.set_scale_factor_override(Some(dpi));
            for (x, y, expected) in [
                (0., 720., Some("crScrollLeft")),
                (7., 720., Some("crScrollLeft")),
                (8., 720., None),
                (5111., 720., None),
                (5112., 720., Some("crScrollRight")),
                (5119., 720., Some("crScrollRight")),
                (2560., 0., Some("crScrollTop")),
                (2560., 7., Some("crScrollTop")),
                (2560., 8., None),
                (2560., 1431., None),
                (2560., 1432., Some("crScrollBottom")),
                (2560., 1439., Some("crScrollBottom")),
                (23., 23., Some("crScrollLeftTop")),
                (5096., 23., Some("crScrollRightTop")),
                (23., 1416., Some("crScrollLeftBottom")),
                (5096., 1416., Some("crScrollRightBottom")),
                (5119., 1439., Some("crScrollRightBottom")),
                (24., 23., None),
                (5095., 23., None),
                (23., 24., None),
                (23., 1415., None),
                (2559., 720., None),
                (-1., 720., None),
                (5120., 720., None),
                (2560., 1440., None),
            ] {
                window.set_physical_cursor_position(Some(bevy::math::DVec2::new(x, y)));
                let edge = window_edge(&window, Some(&pointer));
                assert_eq!(edge_cursor(edge), expected, "{dpi}: {x}, {y}");
                assert_eq!(edge, window_edge(&window, None));
            }
        }
    }

    /// Пик по мешу: луч из камеры в КРОНУ дерева попадает в его коробку,
    /// хотя точка проекции курсора на землю уходит далеко за ствол.
    #[test]
    fn ray_hits_box_above_ground() {
        // Коробка «дерево»: ствол в (0,0), высота 3, полуширина 0.5.
        let (min, max) = (Vec3::new(-0.5, 0.0, -0.5), Vec3::new(0.5, 3.0, 0.5));
        // Луч под 45° сверху-сзади: землю он пробьёт в (0, 0, -2.5),
        // то есть в 2.5 тайла от ствола — круг радиусом 0.6 промахнулся бы.
        let origin = Vec3::new(0.0, 5.0, 2.5);
        let dir = Vec3::new(0.0, -1.0, -1.0).normalize();
        assert!(ray_aabb(origin, dir, min, max).is_some());
        // Тот же луч, сдвинутый вбок на два тайла, мимо.
        assert!(ray_aabb(origin + Vec3::X * 2.0, dir, min, max).is_none());
    }

    /// Ближняя коробка выигрывает у дальней (за деревом может стоять дом).
    #[test]
    fn ray_distance_orders_hits() {
        let dir = Vec3::new(0.0, 0.0, -1.0);
        let near = ray_aabb(
            Vec3::ZERO,
            dir,
            Vec3::new(-1.0, -1.0, -3.0),
            Vec3::new(1.0, 1.0, -2.0),
        )
        .expect("ближняя коробка");
        let far = ray_aabb(
            Vec3::ZERO,
            dir,
            Vec3::new(-1.0, -1.0, -9.0),
            Vec3::new(1.0, 1.0, -8.0),
        )
        .expect("дальняя коробка");
        assert!(near < far, "ближняя {near} должна быть ближе дальней {far}");
    }

    /// Луч, параллельный плите и вне её, не попадает.
    #[test]
    fn ray_parallel_outside_misses() {
        assert!(ray_aabb(
            Vec3::new(0.0, 10.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(-1.0, -1.0, -1.0),
            Vec3::new(1.0, 1.0, 1.0),
        )
        .is_none());
    }

    /// Минимальный 1×1 CUR, 24 bpp, hotspot (3,5), белый непрозрачный пиксель.
    #[test]
    fn decodes_tiny_cur() {
        let mut b = Vec::new();
        b.extend_from_slice(&[0, 0, 2, 0, 1, 0]); // ICONDIR: type=2, count=1
        b.extend_from_slice(&[1, 1, 0, 0]); // w=1,h=1,colors,res
        b.extend_from_slice(&3u16.to_le_bytes()); // hotspotX
        b.extend_from_slice(&5u16.to_le_bytes()); // hotspotY
        b.extend_from_slice(&0u32.to_le_bytes()); // bytesInRes (не проверяем)
        b.extend_from_slice(&22u32.to_le_bytes()); // offset
                                                   // BITMAPINFOHEADER: size40,w1,h2,planes1,bpp24,compr0,...
        b.extend_from_slice(&40u32.to_le_bytes());
        b.extend_from_slice(&1i32.to_le_bytes());
        b.extend_from_slice(&2i32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&24u16.to_le_bytes());
        b.extend_from_slice(&[0u8; 24]); // остаток заголовка
        b.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0]); // XOR: 1px BGR + паддинг до 4
        b.extend_from_slice(&[0u8, 0, 0, 0]); // AND: бит 0 = непрозрачно
        let (w, h, rgba, spot) = decode_cur(&b).expect("cur разобран");
        assert_eq!((w, h), (1, 1));
        assert_eq!(spot, (3, 5));
        assert_eq!(&rgba[..], &[0xFF, 0xFF, 0xFF, 0xFF]);
    }
}
