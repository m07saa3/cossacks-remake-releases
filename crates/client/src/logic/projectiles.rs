//! Снаряды на клиенте: дуга полёта, интерполяция между тиками и вспышка
//! разрыва (запись реестра `client.projectiles-render`).
//!
//! Для столкновений ядро проверяет отрезок между двумя тиками
//! (`sim/src/projectile.rs:331–343`). В снимок кладём высоту конца
//! отрезка по абсолютной дуге [`sim::Projectile::height_at`]. Между тиками
//! интерполируем концы отрезка. Для короткого взрывателя ядро ограничивает
//! путь точкой [`sim::Projectile::burst`]. У стрел и пушек отдельно учитываем
//! сдвиг отображаемого дула при первом показе.

use sim::{Projectile, Propagation, World};
use std::path::{Path, PathBuf};

/// Высота вылета у юнита, тайлы: солдат ростом ≈1.0 тайла
/// (`DefaultScale = 0.5`, `docs/spec/model-scale.md` §4.5), лук/ствол — на
/// уровне плеч.
///
/// ДОЛГ. Оригинал берёт точку рождения снаряда не из константы, а из
/// ОБЪЕКТНЫХ ТОЧЕК актёра стрелка: `_weapon_SetWeaponUseCustomObjPointsOffset`
/// включает этот режим у `STRELA` (`weapon.script:506`), `PPOINTTTOW` (:509) и
/// `PUSSTRELA` (:515) — то есть у лука, у цепочки выстрела башни и у её
/// картечи. Наши 0.8 и [`MUZZLE_BUILDING`] — приближение до импорта объектных
/// точек из `.osm`.
const MUZZLE_UNIT: f32 = 0.8;
#[cfg(test)]
const MUZZLE_BUILDING: f32 = 2.0;
#[cfg(test)]
const IMPACT_H: f32 = 0.15;
/// Срок жизни вспышки разрыва, сек (6 тиков — «несколько тиков» спеки задачи).
pub const BURST_SECS: f32 = 0.3;

/// Чем рисуется снаряд, когда настоящего меша нет (копии игры рядом нет либо
/// у типа снаряда `projbasename = point` — см. [`ProjObject::Point`]).
/// Вид берётся у [`ProjObject`], а тот — у `projbasename` каталога.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjShape {
    /// Тонкий вытянутый примитив, наклонённый по касательной к траектории.
    Arrow,
    /// Тёмная сфера.
    Ball,
}

/// Объект-снаряд оригинала: четвёртый аргумент `_weapon_AddWeapon`
/// (`projbasename`, `weapon.script:39`, значения — константы `cProj*`
/// `weapon.script:297-309`, столбец таблицы `:316-391` — 76 вызовов, плюс
/// нулевое оружие на `:314`).
///
/// Ключевой факт данных: **`cProjNone` = `cProjPoint` = `gc_basename_point` =
/// `'point'`** (`weapon.script:297`, `299`; `dmscript.global:966`), а у
/// `objects/misc/point.prop:13-16` секция `actorproperty` объявлена
/// `Enabled = False` — то есть **у картечи, осколков и всех «держателей»
/// цепочки меша нет вовсе**, их видно только по эффекту (`fx`, тракт `pfx`).
/// Настоящий меш есть ровно у шести объектов
/// (`data/objects/misc/pfx/proj*.prop`) плюс два дебриса.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProjObject {
    /// `point` — невидимая точка-носитель эффекта (картечь `PUSSTRELA*`,
    /// осколки `POINTOTVZRIV`, вспышки `SHOT*`, «держатели» `PPOINTT*`).
    Point,
    /// `projarrow` — стрела и огненная стрела (и воткнувшаяся `STRELDEZ`).
    Arrow,
    /// `projcannonball` — ядро пушки, башни, корабля.
    CannonBall,
    /// `projhowitzerball` — ядро гаубицы `NUCL3M`.
    HowitzerBall,
    /// `projhowitzerballfragment` — шрапнель гаубицы `NUCLMOSKOL`.
    HowitzerFragment,
    /// `projmortarball` — мина мортиры.
    MortarBall,
    /// `projgrenade` — граната гренадёра и мортирка рамного орудия.
    Grenade,
    /// `debris_stone` — каменный обломок (`debrisstone`).
    DebrisStone,
    /// `debris_wood` — деревянный обломок (`debriswood`).
    DebrisWood,
}

impl ProjObject {
    /// `BaseName` объекта: ключ поиска `.prop`
    /// (`data/objects/misc/pfx/<basename>.prop`, у точки —
    /// `data/objects/misc/point.prop`).
    pub const fn basename(self) -> &'static str {
        match self {
            ProjObject::Point => "point",
            ProjObject::Arrow => "projarrow",
            ProjObject::CannonBall => "projcannonball",
            ProjObject::HowitzerBall => "projhowitzerball",
            ProjObject::HowitzerFragment => "projhowitzerballfragment",
            ProjObject::MortarBall => "projmortarball",
            ProjObject::Grenade => "projgrenade",
            ProjObject::DebrisStone => "debris_stone",
            ProjObject::DebrisWood => "debris_wood",
        }
    }

    /// Есть ли у объекта видимый меш (`actorproperty.Enabled`): у `point` —
    /// нет (`point.prop:13-16`).
    pub const fn has_mesh(self) -> bool {
        !matches!(self, ProjObject::Point)
    }

    /// Примитив-заглушка, когда меша игры нет под рукой: стрела — брусок,
    /// всё остальное — шар.
    pub const fn fallback(self) -> ProjShape {
        match self {
            ProjObject::Arrow => ProjShape::Arrow,
            _ => ProjShape::Ball,
        }
    }
}

/// Семейство графического следа. Один и тот же меш стрелы может
/// сопровождаться разными лентами или вовсе не иметь следа.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrailKind {
    Pale,
    Fragment,
    Ember,
    Arrow,
}

/// weapon.script:281–290,427–440. Включая отдельную строку PPOINTTFRAME.
pub fn trail_kind(sid: &str) -> Option<TrailKind> {
    match sid {
        "NUCL2P" | "NUCL2PTOW" | "NUCL2PKOR" | "NUCL3M" | "NUCL3MONO" | "NUCL3MONONEW"
        | "NUCL3MONONEWDMG" | "NUCLGRE" | "PPOINTTFRAME" => Some(TrailKind::Pale),
        "STRELA" => Some(TrailKind::Arrow),
        "NUCLMOSKOL" | "debriswood" | "debrisstone" => Some(TrailKind::Fragment),
        "OSTRELA" => Some(TrailKind::Ember),
        _ => None,
    }
}

/// `weaponsid` → объект-снаряд (`weapon.script:316-391`, столбец
/// `projbasename`). Неизвестный sid — точка: в оригинале `cProjNone` стоит у
/// подавляющего большинства строк таблицы.
pub fn proj_object(sid: &str) -> ProjObject {
    match sid {
        // cProjArrow / cProjArrowGround (`:335`, `:336`, `:337`)
        "STRELA" | "OSTRELA" | "STRELDEZ" => ProjObject::Arrow,
        // cProjCannonBall (`:324`, `:325`, `:326`)
        "NUCL2P" | "NUCL2PTOW" | "NUCL2PKOR" => ProjObject::CannonBall,
        // cProjHowitzerBall (`:327`)
        "NUCL3M" => ProjObject::HowitzerBall,
        // cProjHowitzerBallFragment (`:334`)
        "NUCLMOSKOL" => ProjObject::HowitzerFragment,
        // cProjMortarBall (`:328`, `:329`, `:330`)
        "NUCL3MONO" | "NUCL3MONONEW" | "NUCL3MONONEWDMG" => ProjObject::MortarBall,
        // cProjGrenade (`:332`, `:388`)
        "NUCLGRE" | "PPOINTTFRAME" => ProjObject::Grenade,
        // cProjDebrisStone / cProjDebrisWood (`:381`, `:382`)
        "debrisstone" => ProjObject::DebrisStone,
        "debriswood" => ProjObject::DebrisWood,
        _ => ProjObject::Point,
    }
}

/// `gWeapons[id].brotate` (`weapon.script:54`): «вертеть объект».
///
/// Правило конструктора — `propagation = random1` и `projbasename` не пустой и
/// не `point`, то есть **только дебрис**; сверх него две строки ставят флаг
/// вручную у `STRELA` и `OSTRELA` (`weapon.script:475-480`). Всё остальное,
/// включая **ядро пушки, мину мортиры и гранату, в оригинале не вертится и не
/// доворачивается по траектории** — `brotate` у них ложь.
///
/// Скрипт задаёт `Rotate` и `RotationSpeed` (`weapon.script:928,932-943`).
/// При [`rotate_to_tangent`] движок пропускает вращение со скоростью
/// `2 + RandomExt·4`: переход 0x624ace–0x624ad2 обходит чтение скорости
/// в 0x624af8. У обломков действует ветка `2 + RandomExt·8`.
pub fn brotate(sid: &str, propagation: Propagation) -> bool {
    matches!(sid, "STRELA" | "OSTRELA")
        || (matches!(propagation, Propagation::Random1) && proj_object(sid).has_mesh())
}

/// `RotateToTangent` — «летит носом вперёд».
///
/// Свойство ставится ровно в ОДНОМ месте: внутри ветки `gc_weapon_propagation_fly`
/// разбора способа полёта (`weapon.script:951-952`), значением [`brotate`].
/// У `angle` (ядро пушки, граната, мина) этой строки нет вовсе, а у `random1`
/// (дебрис) включается только `Rotate` — обломок кувыркается вокруг своей оси,
/// но по касательной не доворачивается.
///
/// Итог на данных игры: **носом вперёд летит только стрела** (`STRELA`,
/// `OSTRELA` — единственные `fly` с `brotate = True`, `weapon.script:475-480`).
pub fn rotate_to_tangent(sid: &str, propagation: Propagation) -> bool {
    matches!(propagation, Propagation::Fly) && brotate(sid, propagation)
}

/// Геометрия объекта-снаряда, уже в мировых осях Bevy и в тайлах
/// (`vat::to_world` = `to_bevy(p · DefaultScale)`, как у зданий и декора).
///
/// Все шесть `proj*.osm` — статика в один кадр (`num_frames = 1`, проверено по
/// заголовкам), поэтому ни VAT, ни морфа тут не нужно: обычный `Mesh` +
/// `StandardMaterial` с диффузкой `materials/pfx/<material>.dds`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjModel {
    pub obj: ProjObject,
    pub positions: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    /// `scaleproperty.DefaultScale` объекта (`projarrow` 0.16, `projcannonball`
    /// 0.133, `projgrenade` 0.09, `projmortarball` 0.122, `projhowitzerball`
    /// 0.16) — уже применён к [`Self::positions`], хранится для сверки.
    pub scale: [f32; 3],
    /// Диффузка из `.mat` материала (`Mesh[0].DefaultMaterialName`).
    pub texture: Option<PathBuf>,
}

impl ProjModel {
    /// Габарит в мировых осях: `(min, max)` по трём осям.
    pub fn extent(&self) -> ([f32; 3], [f32; 3]) {
        let mut min = [f32::MAX; 3];
        let mut max = [f32::MIN; 3];
        for p in &self.positions {
            for c in 0..3 {
                min[c] = min[c].min(p[c]);
                max[c] = max[c].max(p[c]);
            }
        }
        (min, max)
    }

    /// Длина по самой длинной оси, тайлы (у стрелы — длина древка).
    pub fn size(&self) -> f32 {
        let (min, max) = self.extent();
        (0..3).fold(0.0f32, |a, c| a.max(max[c] - min[c]))
    }
}

/// Загрузка объекта-снаряда из копии игры: `.prop` → `.actor` → `.osm` + `.mat`.
///
/// Своя короткая цепочка вместо `importer::load_model` по одной причине:
/// `importer::find_prop` ищет `objects/<race>/<sid>.prop` и
/// `objects/<race>/attach/<sid>.prop`, а снаряды лежат в **третьем** месте —
/// `objects/misc/pfx/`. Разбор при этом весь импортёрский
/// (`actor::flatten_prop_with_refurl`, `actor::select_mesh`, `osm::parse`,
/// `text::find_material`), своей грамматики здесь нет.
pub fn load_proj_model(game_dir: &Path, obj: ProjObject) -> anyhow::Result<ProjModel> {
    use anyhow::Context;
    let sid = obj.basename();
    let objects = game_dir.join("data").join("objects").join("misc");
    let prop_path = {
        let pfx = objects.join("pfx").join(format!("{sid}.prop"));
        if pfx.is_file() {
            pfx
        } else {
            objects.join(format!("{sid}.prop"))
        }
    };
    anyhow::ensure!(prop_path.is_file(), "нет {}", prop_path.display());
    let prop = importer::actor::flatten_prop_with_refurl(game_dir, &prop_path);
    let actor_name = importer::actor::get(&prop, "LODActorName")
        .unwrap_or(sid)
        .to_string();
    let default_mesh = importer::actor::get(&prop, "DefaultMeshName").map(str::to_string);
    let material = importer::actor::get(&prop, "DefaultMaterialName")
        .unwrap_or(sid)
        .to_string();
    let scale = importer::scale_from_flat(&prop).xyz;

    let actors_root = game_dir.join("data").join("actors");
    let actor_path = importer::text::find_file(&actors_root, &actor_name, "actor")
        .with_context(|| format!("{actor_name}.actor не найден"))?;
    let actor_flat = importer::actor::flatten(&std::fs::read_to_string(&actor_path)?);
    let mesh_path = importer::actor::select_mesh(game_dir, &actor_flat, default_mesh.as_deref())
        .with_context(|| format!("в {} не выбран меш", actor_path.display()))?;
    let bytes = std::fs::read(&mesh_path)
        .with_context(|| format!("не читается {}", mesh_path.display()))?;
    let model = importer::osm::parse(&bytes).with_context(|| format!("{}", mesh_path.display()))?;
    let frames: importer::VertexFrames = model.frames.into_iter().map(|f| f.positions).collect();
    let (frames, uvs, indices) = importer::build_render_mesh(&frames, &model.uv, &model.tris);
    let positions = frames
        .first()
        .map(|f| f.iter().map(|p| crate::vat::to_world(*p, scale)).collect())
        .unwrap_or_default();
    Ok(ProjModel {
        obj,
        positions,
        uvs,
        indices,
        scale,
        texture: importer::text::find_material(game_dir, &material).and_then(|m| m.texture),
    })
}

/// Плоский взгляд на слот `World::projectiles` (индекс = индекс слота, включая
/// мёртвые — они держат индексацию, как у юнитов).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectileView {
    pub generation: u32,
    pub alive: bool,
    pub trail: Option<TrailKind>,
    /// Объект-снаряд оригинала ([`proj_object`] по `weaponsid`) — какой меш
    /// рисовать.
    pub obj: ProjObject,
    /// Примитив-заглушка, когда меша нет ([`ProjObject::fallback`]).
    pub shape: ProjShape,
    /// `RotateToTangent` ([`rotate_to_tangent`]): ориентировать ли снаряд по
    /// касательной к траектории. Истина только у стрел.
    pub tangent: bool,
    /// Точка вылета в мире сима (x, y).
    pub start: [f32; 2],
    /// Tower children share the root's sound. Their initial interpolation
    /// begins at the absolute height of the actual selected opening.
    pub tower_start_y: Option<f32>,
    /// Конец полёта по взрывателю. При раннем столкновении вспышка ближе.
    pub burst: [f32; 2],
    /// Доля пути 0..1 ([`sim::Projectile::progress`]).
    pub progress: f32,
    /// Абсолютная высота в текущем тике.
    pub height: f32,
    /// Производная высоты по доле пути для наклона стрелы.
    pub slope: f32,
    /// Радиус урона по площади, тайлы — размер вспышки разрыва.
    pub blast: f32,
    /// Standard cannon shell or canister; child effects carry the visual impact.
    pub child_impact_fx: bool,
    pub release: Option<ArrowRelease>,
}

/// unit.script:1703–1714,1739–1745,1772–1778,1800–1805.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Artillery {
    Cannon(u8),
    Howitzer,
    Mortar,
    Multicannon,
}

impl Artillery {
    pub fn for_hit(world: &World, hit: &super::anim::StrikeHit) -> Option<Self> {
        let class = world.classes.get(hit.class as usize)?;
        let slot = class.slot(hit.weapon_slot)?;
        let sid = world.weapons.get(slot.weapon_type as usize)?.sid.as_str();
        match (class.sid.as_str(), hit.weapon_slot, sid) {
            ("cannon", 0, "PPOINTT") | ("cannon", 1, "PSMPOINTTPUS") => {
                Some(Self::Cannon(hit.weapon_slot))
            }
            ("howitzer", 0, "DIMMORT1") => Some(Self::Howitzer),
            ("mortar", 0, "DIMMORT2NEW") => Some(Self::Mortar),
            ("multicannon", 0, "PSMPOINTT") => Some(Self::Multicannon),
            _ => None,
        }
    }

    // weapon.script:508,512–520. Later canister children inherit the burst.
    fn for_child(class: &str, weapon: &str) -> Option<Self> {
        match (class, weapon) {
            ("cannon", "NUCL2P") => Some(Self::Cannon(0)),
            ("cannon", "PUSSTRELAPUS" | "PUSSTRELA1PUS" | "PUSSTRELA2PUS") => Some(Self::Cannon(1)),
            ("howitzer", "NUCL3M") => Some(Self::Howitzer),
            ("mortar", "NUCL3MONONEW") => Some(Self::Mortar),
            ("multicannon", "PUSSTRELA" | "PUSSTRELA1" | "PUSSTRELA2") => Some(Self::Multicannon),
            _ => None,
        }
    }

    /// objcustom.cfg:26135–26176. The model faces -Z.
    pub fn local(self) -> [f32; 3] {
        match self {
            Self::Cannon(_) => [0., 0.5625, -0.4],
            Self::Howitzer => [0., 0.7125, -0.018],
            Self::Mortar => [0., 0.4375, -0.095],
            Self::Multicannon => [0., 0.8, -0.425],
        }
    }
}

pub fn cannon_slot(world: &World, hit: &super::anim::StrikeHit) -> Option<u8> {
    match Artillery::for_hit(world, hit)? {
        Artillery::Cannon(slot) => Some(slot),
        _ => None,
    }
}

/// Birth snapshot, retained only for this projectile generation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArrowRelease {
    owner: sim::UnitId,
    class: u16,
    facing: (f32, f32),
    strike_seq: u16,
    root: Option<(f32, f32)>,
    local: [f32; 3],
    start_y: f32,
    slope: f32,
    offset: Option<[f32; 3]>,
    artillery: Option<(Artillery, f32)>,
}

// Project-authored pivot estimates, tile units; forward is -Z.
fn arrow_anchor(sid: &str) -> [f32; 3] {
    match sid {
        "archer" | "archerdip" | "archertur" | "archerturdip" | "archersco" | "archerscodip" => {
            [0.0, 0.85, -0.35]
        }
        "tatar" => [0.0, 1.35, -0.35],
        _ => [0.0, MUZZLE_UNIT, 0.0],
    }
}

impl ProjectileView {
    /// Пустой слот: поколение и `alive` настоящие, геометрии нет.
    const fn dead(generation: u32) -> Self {
        ProjectileView {
            generation,
            alive: false,
            trail: None,
            obj: ProjObject::Point,
            shape: ProjShape::Ball,
            tangent: false,
            start: [0.0, 0.0],
            tower_start_y: None,
            burst: [0.0, 0.0],
            progress: 0.0,
            height: 0.0,
            slope: 0.0,
            blast: 0.0,
            child_impact_fx: false,
            release: None,
        }
    }

    fn sample(&self, prev: &Self, alpha: f32) -> ProjSample {
        let a = alpha.clamp(0.0, 1.0);
        let lerp = |x: f32, y: f32| x + (y - x) * a;
        let s = lerp(prev.progress, self.progress);
        let (hx, hz) = (self.burst[0] - self.start[0], self.burst[1] - self.start[1]);
        let base = [
            self.start[0] + hx * s,
            lerp(prev.height, self.height),
            self.start[1] + hz * s,
        ];
        let mut pos = base;
        let mut velocity = [hx, lerp(prev.slope, self.slope), hz];
        if let Some(d) = self.release.and_then(|r| r.offset) {
            let remaining = if let Some((_, join)) = self.release.and_then(|r| r.artillery) {
                if join > 0.0 {
                    (1.0 - s / join).clamp(0.0, 1.0)
                } else {
                    1.0
                }
            } else {
                1.0 - s
            };
            let factor = if self.release.is_some_and(|r| r.artillery.is_some()) {
                remaining
            } else {
                remaining * remaining
            };
            for axis in 0..3 {
                pos[axis] += factor * d[axis];
                velocity[axis] -= 2.0 * remaining * d[axis];
            }
        }
        ProjSample {
            pos,
            base_pos: base,
            dir: normalize(velocity),
            obj: self.obj,
            shape: self.shape,
            tangent: self.tangent,
        }
    }
}

/// Кадровая выборка снаряда для рендера.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjSample {
    /// (x, абсолютная высота, z) — сим (x, y) лежит на плоскости XZ.
    pub pos: [f32; 3],
    /// Uncorrected position for visibility checks.
    pub base_pos: [f32; 3],
    /// Единичное направление скорости (для наклона стрелы).
    pub dir: [f32; 3],
    pub obj: ProjObject,
    pub shape: ProjShape,
    /// `brotate`: доворачивать ли меш по [`Self::dir`].
    pub tangent: bool,
}

/// Вспышка разрыва — чисто клиентская запись (в симе взрыв мгновенный).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Burst {
    /// Стабильный ключ для маппинга на entity рендера.
    pub key: u64,
    /// Точка разрыва в мире сима.
    pub x: f32,
    pub y: f32,
    /// Радиус урона по площади, тайлы (`gWeapons[id].radius`).
    pub radius: f32,
    /// Стрела (пыль) против ядра/картечи (огненная вспышка).
    pub arrow: bool,
    /// Audio remains on the burst even when the diagnostic disc is suppressed.
    pub child_impact_fx: bool,
    pub age: f32,
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len < 1e-6 {
        return [0.0, 1.0, 0.0];
    }
    [v[0] / len, v[1] / len, v[2] / len]
}

/// Снимок всех слотов снарядов (O(n), зовётся раз на исполненный тик).
pub fn view(w: &World) -> Vec<ProjectileView> {
    w.projectiles.iter().map(|p| build(w, p)).collect()
}

#[derive(Clone, Copy)]
pub enum ImpactView {
    Contact {
        slot: u32,
        generation: u32,
        at: [f32; 2],
    },
    TowerShot([f32; 2]),
}

/// weapon.script:399–409,1146–1148. PPOINTTTOW requests one shot
/// sound at the root, independently of the three child launch points.
pub fn impacts(w: &World) -> Vec<ImpactView> {
    w.projectile_impacts
        .iter()
        .filter_map(|hit| {
            let at = [hit.at.x.to_num(), hit.at.y.to_num()];
            if hit.weapon == sim::weapon::W_PPOINTTTOW {
                return Some(ImpactView::TowerShot(at));
            }
            let (slot, generation) = hit.source?;
            Some(ImpactView::Contact {
                slot,
                generation,
                at,
            })
        })
        .collect()
}

fn build(w: &World, p: &Projectile) -> ProjectileView {
    if !p.alive {
        return ProjectileView::dead(p.generation);
    }
    let Some(wt) = w.weapons.get(p.weapon as usize) else {
        return ProjectileView::dead(p.generation);
    };
    // Дистанция до точки ПРИЦЕЛИВАНИЯ: по ней ядро считало взрыватель, по ней
    // же считается форма параболы.
    let aim_dist = (p.dest - p.start).len();
    let total = wt.flight_ticks(aim_dist);
    let burst = p.burst(&w.weapons);
    let flown = total.saturating_sub(p.fuse);
    let progress = p.progress(total);
    let height = p.height_at(&w.weapons, progress).to_num::<f32>();
    // Производная квадратичной дуги из трёх отсчётов по тому же пути.
    // Нужна только для наклона стрел, в том числе на первом кадре.
    let tangent = rotate_to_tangent(&wt.sid, wt.propagation);
    let slope_at = |f: f32| {
        let start = p.start_y.to_num::<f32>();
        let end = p.height_at(&w.weapons, sim::Fx::ONE).to_num::<f32>();
        let middle = p.height_at(&w.weapons, sim::Fx::ONE / 2).to_num::<f32>();
        end - start + 4.0 * (middle - (start + end) * 0.5) * (1.0 - 2.0 * f)
    };
    let slope = if tangent {
        slope_at(progress.to_num())
    } else {
        0.0
    };
    // Вид снаряда — по `projbasename` ТИПА СНАРЯДА, а не по виду урона слота
    // стрелка: у башни вся цепочка `PPOINTTTOW` идёт как `KIND_CANNONBALL`, но
    // рисуются в ней разные вещи — ядро `projcannonball` и картечь-точка.
    let obj = proj_object(&wt.sid);
    let mut release = if flown == 1 && tangent {
        match p.owner {
            Some(sim::Target::Unit(owner)) => w
                .units
                .get(owner.index as usize)
                .filter(|u| u.generation == owner.generation)
                .map(|u| ArrowRelease {
                    owner,
                    class: u.class,
                    facing: (u.facing.x.to_num(), u.facing.y.to_num()),
                    strike_seq: u.strike_seq,
                    root: None,
                    local: arrow_anchor(&w.classes[u.class as usize].sid),
                    start_y: p.start_y.to_num(),
                    slope: slope_at(0.),
                    offset: None,
                    artillery: None,
                }),
            _ => None,
        }
    } else {
        None
    };
    if flown <= 1 {
        if let Some(sim::Target::Unit(owner)) = p.owner {
            if let Some(u) = w
                .units
                .get(owner.index as usize)
                .filter(|u| u.generation == owner.generation)
            {
                let class = &w.classes[u.class as usize];
                if let Some(gun) = Artillery::for_child(&class.sid, &wt.sid) {
                    release = Some(ArrowRelease {
                        owner,
                        class: u.class,
                        facing: (u.facing.x.to_num(), u.facing.y.to_num()),
                        strike_seq: u.strike_seq,
                        root: None,
                        local: gun.local(),
                        start_y: p.start_y.to_num(),
                        slope: 0.,
                        offset: None,
                        artillery: Some((gun, progress.to_num())),
                    });
                }
            }
        }
    }
    ProjectileView {
        generation: p.generation,
        alive: true,
        trail: trail_kind(&wt.sid),
        obj,
        shape: obj.fallback(),
        tangent,
        start: [p.start.x.to_num::<f32>(), p.start.y.to_num::<f32>()],
        tower_start_y: (matches!(p.owner, Some(sim::Target::Building(_)))
            && matches!(wt.sid.as_str(), "PUSSTRELA" | "PUSSTRELA1" | "NUCL2PTOW"))
        .then(|| p.start_y.to_num()),
        burst: [burst.x.to_num::<f32>(), burst.y.to_num::<f32>()],
        progress: progress.to_num::<f32>(),
        height,
        slope,
        blast: wt.radius.to_num::<f32>(),
        child_impact_fx: matches!(
            wt.sid.as_str(),
            "NUCL2P"
                | "PUSSTRELAPUS"
                | "PUSSTRELA1PUS"
                | "PUSSTRELA2PUS"
                | "PUSSTRELA4PUS"
                | "PUSSTRELA5PUS"
                | "PUSSTRELA6PUS"
        ),
        release,
    }
}

/// Рождение снаряда в тике — звук выстрела (стрела/ядро) от точки вылета.
/// Копится за кадр и опустошается звуковым слоем ([`ProjInterp::take_births`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjBirth {
    pub x: f32,
    pub y: f32,
    /// Стрела (`arrow`) против ядра/картечи (`shotcannon`).
    pub arrow: bool,
}

/// Снимки prev/curr слотов снарядов и вспышки разрывов. Ведётся ровно как
/// [`crate::logic::interp::Interp`] у юнитов: снимок на исполненный тик, кадр
/// рисует lerp(prev, curr, alpha), исчезновение слота рождает эффект.
#[derive(Default)]
pub struct ProjInterp {
    pub prev: Vec<ProjectileView>,
    pub curr: Vec<ProjectileView>,
    pub bursts: Vec<Burst>,
    /// Рождения снарядов за кадр (звук выстрела); опустошается звуком.
    births: Vec<ProjBirth>,
    next_key: u64,
}

impl ProjInterp {
    pub fn new() -> Self {
        ProjInterp::default()
    }

    /// Мир заменён целиком (снапшот входа/лечения, конец догона): prev = curr,
    /// вспышек не собираем — иначе весь догон высыпался бы ковром взрывов.
    pub fn resync(&mut self, mut snap: Vec<ProjectileView>) {
        for p in &mut snap {
            p.release = None;
        }
        self.births.clear();
        self.prev = snap.clone();
        self.curr = snap;
    }

    /// Исполнен один тик. Исчезновение слота или смена поколения даёт разрыв,
    /// появление живого поколения — выстрел.
    pub fn push(&mut self, snap: Vec<ProjectileView>, impacts: &[ImpactView]) {
        std::mem::swap(&mut self.prev, &mut self.curr);
        self.curr = snap;
        // При раннем столкновении симуляция уточняет конец полёта (N-C147).
        // Без события остаётся точка по взрывателю. Новое поколение не трогаем.
        for &hit in impacts {
            let (slot, generation, at) = match hit {
                ImpactView::TowerShot([x, y]) => {
                    self.births.push(ProjBirth { x, y, arrow: false });
                    continue;
                }
                ImpactView::Contact {
                    slot,
                    generation,
                    at,
                } => (slot, generation, at),
            };
            if let Some(old) = self
                .prev
                .get_mut(slot as usize)
                .filter(|p| p.generation == generation)
            {
                old.burst = at;
            }
        }
        // Разрывы: слот был жив, стал мёртв/иным поколением.
        for i in 0..self.prev.len() {
            let p = self.prev[i];
            if !p.alive || p.blast <= 0.0 {
                continue;
            }
            let gone = match self.curr.get(i) {
                Some(c) => !c.alive || c.generation != p.generation,
                None => true,
            };
            if gone {
                let key = self.next_key;
                self.next_key += 1;
                self.bursts.push(Burst {
                    key,
                    x: p.burst[0],
                    y: p.burst[1],
                    radius: p.blast,
                    arrow: p.shape == ProjShape::Arrow,
                    child_impact_fx: p.child_impact_fx,
                    age: 0.0,
                });
            }
        }
        // Рождения: слот стал жив (или сменил поколение) — выстрел от точки
        // вылета. Звук снаряда идёт отсюда, а не от стрелка (`sounds.md` §3.5).
        for (i, c) in self.curr.iter_mut().enumerate() {
            if !c.alive {
                continue;
            }
            let born = match self.prev.get(i) {
                Some(p) => !p.alive || p.generation != c.generation,
                None => true,
            };
            if !born {
                c.release = self.prev[i].release;
                if let Some(r) = c.release.as_mut() {
                    if let Some((slot, 0.0)) = r.artillery {
                        r.artillery = Some((slot, c.progress));
                    }
                }
            }
            // Only standard cannons already request their sound from the strike.
            let cannon_sound = c
                .release
                .is_some_and(|r| matches!(r.artillery, Some((Artillery::Cannon(_), _))));
            if born && c.tower_start_y.is_none() && !cannon_sound {
                self.births.push(ProjBirth {
                    x: c.start[0],
                    y: c.start[1],
                    arrow: c.shape == ProjShape::Arrow,
                });
            }
        }
    }

    /// Match candidate births against confirmed shots of this displayed tick.
    pub fn confirm_artillery_births(
        &self,
        snap: &mut [ProjectileView],
        hits: &[super::anim::StrikeHit],
        world: &World,
    ) {
        use std::collections::HashMap;
        let shots: HashMap<_, _> = hits
            .iter()
            .filter_map(|h| Some((h.id, (Artillery::for_hit(world, h)?, h))))
            .collect();
        for (i, p) in snap.iter_mut().enumerate() {
            let Some(r) = p.release.as_mut() else {
                continue;
            };
            let Some((gun, _)) = r.artillery else {
                continue;
            };
            if self
                .curr
                .get(i)
                .is_some_and(|old| old.alive && old.generation == p.generation)
            {
                continue;
            }
            if let Some((_, h)) = shots
                .get(&r.owner)
                .filter(|(kind, h)| *kind == gun && h.class == r.class)
            {
                r.facing = h.facing;
                r.strike_seq = h.strike_seq;
                r.root = Some((h.x, h.y));
            } else {
                p.release = None;
            }
        }
    }

    /// Freeze the anchor once; use the displayed root for the final tick of
    /// the frame and the shot snapshot for skipped ticks.
    pub fn anchor_births(
        &mut self,
        interp: &super::interp::Interp,
        displayed_alpha: Option<f32>,
        ground: impl Fn(f32, f32) -> f32,
    ) {
        for p in &mut self.curr {
            let Some(r) = p.release.as_mut().filter(|r| r.offset.is_none()) else {
                continue;
            };
            let mut root = r.root.unwrap_or((p.start[0], p.start[1]));
            let mut yaw = super::interp::spawn_yaw(r.facing);
            if r.artillery.is_some() || r.local != [0.0, MUZZLE_UNIT, 0.0] {
                let i = r.owner.index as usize;
                if let Some(pos) = displayed_alpha
                    .filter(|_| {
                        interp.curr.get(i).is_some_and(|u| {
                            u.id == r.owner && u.class == r.class && u.strike_seq == r.strike_seq
                        })
                    })
                    .and_then(|alpha| interp.pos(i, alpha))
                {
                    root = pos;
                    yaw = interp.facing.get(i).copied().unwrap_or(yaw);
                }
            }
            let [lx, ly, lz] = r.local;
            let (sin, cos) = yaw.sin_cos();
            let x = root.0 + cos * lx + sin * lz;
            let z = root.1 - sin * lx + cos * lz;
            r.offset = Some([
                x - p.start[0],
                ground(root.0, root.1) + ly - r.start_y,
                z - p.start[1],
            ]);
        }
    }

    /// Забрать накопленные за кадр рождения снарядов (для звука выстрела).
    pub fn take_births(&mut self) -> Vec<ProjBirth> {
        std::mem::take(&mut self.births)
    }

    /// Выборка слота `i` при фазе `alpha` (None — снаряд не рисуется).
    /// New flying arrows interpolate from their actual launch; other births snap.
    pub fn sample(&self, i: usize, alpha: f32) -> Option<ProjSample> {
        let c = self.curr.get(i)?;
        if !c.alive {
            return None;
        }
        let prev = self
            .prev
            .get(i)
            .filter(|p| p.alive && p.generation == c.generation)
            .unwrap_or(c);
        let launch = c
            .release
            .map(|r| (r.start_y, r.slope))
            .or_else(|| c.tower_start_y.map(|y| (y, 0.)));
        if let Some((height, slope)) = launch.filter(|_| std::ptr::eq(prev, c)) {
            let start = ProjectileView {
                progress: 0.0,
                height,
                slope,
                ..*c
            };
            let mut sample = c.sample(&start, alpha);
            sample.base_pos = c.sample(c, 1.0).base_pos;
            Some(sample)
        } else {
            Some(c.sample(prev, alpha))
        }
    }

    /// Старение и отсев догоревших вспышек.
    pub fn age_bursts(&mut self, dt_secs: f32) {
        for b in &mut self.bursts {
            b.age += dt_secs;
        }
        self.bursts.retain(|b| b.age < BURST_SECS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::class::KIND_ARROW;
    use sim::fx::Fx;
    use sim::weapon::{W_NUCL2P, W_PUSSTRELA, W_STRELA};
    use sim::{Map, Target, UnitId, V2};

    fn world_with(weapon: u16, kind: u8, from: V2, dest: V2) -> World {
        let owner = Target::Unit(UnitId {
            index: 0,
            generation: 0,
        });
        world_owned_by(weapon, kind, from, dest, owner)
    }

    /// Тот же мир с одним снарядом, но стрелок задан явно: у здания высота
    /// вылета другая (бойница башни против плеча солдата).
    fn world_owned_by(weapon: u16, kind: u8, from: V2, dest: V2, owner: Target) -> World {
        let mut w = World::new(1, Map::open(64, 64), Vec::new());
        let wt = &w.weapons[weapon as usize];
        let fuse = wt.flight_ticks((dest - from).len());
        let elevated = weapon == W_STRELA || weapon == W_PUSSTRELA;
        let start_y = match owner {
            Target::Building(_) => MUZZLE_BUILDING,
            _ => MUZZLE_UNIT,
        };
        w.projectiles.push(Projectile {
            generation: 0,
            alive: true,
            weapon,
            owner: Some(owner),
            owner_player: 0,
            owner_damage: 15,
            kind,
            target: None,
            start: from,
            dest,
            start_y: if elevated {
                Fx::from_num(start_y)
            } else {
                Fx::ZERO
            },
            dest_y: if elevated {
                Fx::from_num(IMPACT_H)
            } else {
                Fx::ZERO
            },
            fuse,
        });
        w
    }

    fn sample_at(w: &World, s: f32) -> ProjSample {
        let mut p = w.projectiles[0].clone();
        let tick = p.fuse as f32 * s;
        p.fuse -= tick.floor() as u32;
        let mut interp = ProjInterp::new();
        interp.resync(vec![build(w, &p)]);
        p.fuse = p.fuse.saturating_sub(1);
        interp.push(vec![build(w, &p)], &[]);
        interp.sample(0, tick.fract()).unwrap()
    }

    fn arrow_at(dist: i32) -> World {
        world_with(
            W_STRELA,
            KIND_ARROW,
            V2::from_int(10, 10),
            V2::from_int(10 + dist, 10),
        )
    }

    /// `docs/spec/projectiles.md` §8 №13: стрела `physvalue 25` → 15 тайл/с,
    /// 15 тайлов = 20 тиков = 1 с; высшая точка дуги `g·T²/8 = 11.5/8`.
    #[test]
    fn arrow_arc_matches_catalog() {
        let w = arrow_at(15);
        let v = view(&w).remove(0);
        assert_eq!(v.shape, ProjShape::Arrow);
        assert_eq!(w.projectiles[0].fuse, 20);
        assert_eq!(w.weapons[W_STRELA as usize].gravity.to_num::<f32>(), 11.5);
        let mid = sample_at(&w, 0.5).pos;
        let apex = mid[1];
        let want = 11.5 / 8.0 + (MUZZLE_UNIT + IMPACT_H) / 2.0;
        assert!((apex - want).abs() < 1e-3, "apex={apex}, ждали {want}");
        // Концы: вылет с плеча, приход в корпус цели.
        assert!((sample_at(&w, 0.0).pos[1] - MUZZLE_UNIT).abs() < 1e-4);
        assert!((sample_at(&w, 1.0).pos[1] - IMPACT_H).abs() < 1e-4);
        // Горизонталь — ровно между start и burst.
        assert!((mid[0] - 17.5).abs() < 1e-3 && (mid[2] - 10.0).abs() < 1e-3);
    }

    /// Ядро пушки (`angle` 10°, g = 3.75) на 40.5 тайла: T = 1.952 с (39 тиков
    /// у ядра); высшая точка — та, что считает ЯДРО для столкновений
    /// (`WeaponType::apex`, N-C142): у `angle` это `D·tanθ/4 = 40.5·0.1763/4
    /// = 1.785` тайла, от гравитации не зависит (§8 «проверочные вычисления»
    /// давали `3.75·1.95²/8 = 1.79` — та же величина через `T`).
    #[test]
    fn cannonball_arc_matches_catalog() {
        let w = world_with(
            W_NUCL2P,
            sim::class::KIND_CANNONBALL,
            V2::from_int(4, 4),
            V2::new(Fx::from_num(445) / 10, Fx::from_num(4)),
        );
        let v = view(&w).remove(0);
        assert_eq!(v.shape, ProjShape::Ball);
        assert_eq!(w.projectiles[0].fuse, 39);
        let core_apex = w.weapons[W_NUCL2P as usize]
            .apex(Fx::from_num(405) / 10)
            .to_num::<f32>();
        assert!((core_apex - 1.785).abs() < 5e-3, "D·tanθ/4: {core_apex}");
        // Апогей посередине отрезка 19–20, клиент рисует высоту хорды.
        let apex = sample_at(&w, 0.5).pos[1];
        assert!((apex - core_apex).abs() < 0.002);
        for tick in 0..=39 {
            let core_h = w.weapons[W_NUCL2P as usize]
                .height_at(Fx::from_num(405) / 10, tick)
                .to_num::<f32>();
            let ours = sample_at(&w, tick as f32 / 39.0).pos[1];
            assert!(
                (ours - core_h).abs() < 1e-5,
                "тик {tick}: {ours} против {core_h}"
            );
        }
    }

    /// Наклон: на вылете вверх, на приходе вниз, в высшей точке — почти
    /// горизонтально.
    #[test]
    fn projectile_y_uses_the_absolute_start_and_end_through_a_ridge() {
        let mut world = world_with(
            W_NUCL2P,
            sim::class::KIND_CANNONBALL,
            V2::from_int(5, 20),
            V2::from_int(30, 20),
        );
        world.map.set_height(17, 20, Fx::from_num(14));
        let p = &mut world.projectiles[0];
        p.start_y = Fx::from_num(3);
        p.dest_y = Fx::from_num(7);
        assert_eq!(sample_at(&world, 0.).pos[1], 3.);
        assert_eq!(sample_at(&world, 1.).pos[1], 7.);
        let middle = sample_at(&world, 0.5).pos;
        let expected = world.projectiles[0]
            .height_at(&world.weapons, Fx::ONE / 2)
            .to_num::<f32>();
        assert!((middle[1] - expected).abs() < 0.01);
        assert!(middle[1] < 8.);
    }

    #[test]
    fn tilt_follows_tangent() {
        let w = arrow_at(15);
        assert!(
            sample_at(&w, 0.0).dir[1] > 0.3,
            "на вылете стрела смотрит вверх"
        );
        assert!(sample_at(&w, 1.0).dir[1] < -0.3, "на приходе — вниз");
        assert!(
            sample_at(&w, 0.5).dir[1].abs() < 0.15,
            "в апогее почти плоско"
        );
        // Направление в плане совпадает с направлением полёта (+x).
        assert!(sample_at(&w, 0.5).dir[0] > 0.9);
    }

    /// Картечь башни рвётся ТАМ, ГДЕ ОКАЗАЛАСЬ (`weapon.script:349`,
    /// `Projectile::burst`), а не в точке прицеливания: полёт клиента обязан
    /// обрываться на 1.2 тайла от ствола, а не тянуться все десять.
    #[test]
    fn cannister_flight_stops_at_burst_point() {
        let w = world_with(
            W_PUSSTRELA,
            sim::class::KIND_CANNONBALL,
            V2::from_int(0, 0),
            V2::from_int(10, 0),
        );
        let v = view(&w).remove(0);
        assert!((v.burst[0] - 1.2).abs() < 1e-3, "burst={:?}", v.burst);
        let end = sample_at(&w, 1.0).pos;
        assert!((end[0] - 1.2).abs() < 1e-3, "конец полёта {end:?}");
        // Взрыватель короче полёта до цели: дуга — обрывок начального подъёма.
        let wt = &w.weapons[W_PUSSTRELA as usize];
        let dist = Fx::from_num(10);
        let fuse = w.projectiles[0].fuse;
        assert!(fuse < wt.full_flight_ticks(dist));
        let expected = w.projectiles[0]
            .height_at(&w.weapons, Fx::ONE)
            .to_num::<f32>();
        assert!((end[1] - expected).abs() < 1e-6);
        assert!(sample_at(&w, 0.5).pos[1] > 0.02);
    }

    /// Картечь БАШНИ рвётся в воздухе у самого ствола, а не втыкается в землю:
    /// спуск с бойницы (`MUZZLE_BUILDING` 2.0 тайла) к корпусу цели идёт по
    /// доле ПОЛНОГО пути до точки прицеливания, а видно из него только первые
    /// 1.2 тайла из тринадцати. Заодно единственная ветка `MUZZLE_BUILDING`.
    #[test]
    fn tower_cannister_bursts_in_the_air_at_the_muzzle() {
        let w = world_owned_by(
            W_PUSSTRELA,
            sim::class::KIND_CANNONBALL,
            V2::from_int(0, 0),
            V2::from_int(13, 0),
            Target::Building(sim::BuildingId {
                index: 0,
                generation: 0,
            }),
        );
        assert_eq!(sample_at(&w, 0.0).pos[1], MUZZLE_BUILDING);
        let end = sample_at(&w, 1.0);
        assert!(
            end.pos[1] > 1.5,
            "разрыв в воздухе у бойницы, а не в земле: {:?}",
            end.pos
        );
        assert!(
            end.dir[1].abs() < 0.15,
            "обрывок дуги почти горизонтален: {:?}",
            end.dir
        );
        // Земли шар не касается нигде на видимом отрезке.
        for i in 0..=10 {
            let s = i as f32 / 10.0;
            let pos = sample_at(&w, s).pos;
            assert!(pos[1] > 1.5, "s={s}: {pos:?}");
        }
    }

    /// Меш — по `projbasename` типа снаряда, а не по виду урона стрелка:
    /// стрела рисуется `projarrow`, ядро — `projcannonball`, а картечь башни —
    /// **ничем** (`cProjPoint`, `weapon.script:349`), хотя её `kind` тот же
    /// `cannonball`, что у ядра.
    #[test]
    fn mesh_comes_from_projbasename_not_from_damage_kind() {
        let arrow = view(&arrow_at(10)).remove(0);
        assert_eq!(arrow.obj, ProjObject::Arrow);
        assert_eq!(arrow.shape, ProjShape::Arrow);

        let ball = world_with(
            W_NUCL2P,
            sim::class::KIND_CANNONBALL,
            V2::from_int(0, 0),
            V2::from_int(20, 0),
        );
        let ball = view(&ball).remove(0);
        assert_eq!(ball.obj, ProjObject::CannonBall);
        assert!(ball.child_impact_fx);

        let cannister = world_with(
            W_PUSSTRELA,
            sim::class::KIND_CANNONBALL,
            V2::from_int(0, 0),
            V2::from_int(10, 0),
        );
        let cannister = view(&cannister).remove(0);
        assert!(!cannister.child_impact_fx);
        assert_eq!(cannister.obj, ProjObject::Point, "картечь — cProjPoint");
        assert!(
            !cannister.obj.has_mesh(),
            "у точки меша нет (point.prop:13)"
        );
        assert_eq!(cannister.shape, ProjShape::Ball, "заглушка — шар");
    }

    /// Два РАЗНЫХ вращения оригинала, которые легко слить в одно.
    ///
    /// `brotate` (`weapon.script:54` + ручные `:475-480`) — «вертеть объект
    /// вокруг своей оси» (`Rotate` + `RotationSpeed`, `:928`, `932-943`): истинен
    /// у стрел и у дебриса. `RotateToTangent` (`:952`) ставится ТОЛЬКО внутри
    /// ветки `fly` (`:951`) — поэтому носом вперёд летит одна стрела: у дебриса
    /// `random1`, у ядра и гранаты `angle`, и этой строки к ним не применяют.
    #[test]
    fn only_arrows_rotate_to_tangent() {
        // Флаг каталога: стрелы и дебрис.
        assert!(brotate("STRELA", Propagation::Fly));
        assert!(brotate("OSTRELA", Propagation::Fly));
        assert!(brotate("debrisstone", Propagation::Random1));
        assert!(brotate("debriswood", Propagation::Random1));
        // random1 без меша (`POINTOTVZRIVFRAME`, cProjNone) — не вертится.
        assert!(!brotate("POINTOTVZRIVFRAME", Propagation::Random1));
        assert!(!brotate("NUCL2P", Propagation::Angle));
        assert!(!brotate("PUSSTRELA", Propagation::Fly));

        // Доворот по траектории: только стрелы, и только потому, что они `fly`.
        assert!(rotate_to_tangent("STRELA", Propagation::Fly));
        assert!(rotate_to_tangent("OSTRELA", Propagation::Fly));
        assert!(
            !rotate_to_tangent("debrisstone", Propagation::Random1),
            "обломок кувыркается вокруг оси, но носом вперёд не летит"
        );
        assert!(!rotate_to_tangent("NUCL2P", Propagation::Angle));
        assert!(!rotate_to_tangent("NUCLGRE", Propagation::Angle));
        assert!(!rotate_to_tangent("NUCL3MONONEW", Propagation::Angle));
        assert!(!rotate_to_tangent("PUSSTRELA", Propagation::Fly));
        assert!(view(&arrow_at(10))[0].tangent);
    }

    /// Весь каталог ядра разложен по объектам без «сюрпризов»: меш есть ровно у
    /// перечисленных в `weapon.script:316-391` типов, у остальных 37 — точка.
    /// (`debrisstone` пришёл в каталог ядра кирпичом N-R1-e; раскладка на
    /// объект у клиента была заведена заранее, `:163`.)
    #[test]
    fn whole_catalog_maps_to_objects() {
        let w = World::new(1, Map::open(8, 8), Vec::new());
        let with_mesh: Vec<&str> = w
            .weapons
            .iter()
            .filter(|wt| proj_object(&wt.sid).has_mesh())
            .map(|wt| wt.sid.as_str())
            .collect();
        assert_eq!(
            with_mesh,
            vec![
                "NUCL2P",
                "NUCL2PTOW",
                "NUCLGRE",
                "STRELA",
                "OSTRELA",
                "NUCL3M",
                "NUCL3MONONEW",
                "NUCL3MONONEWDMG",
                "NUCLMOSKOL",
                "PPOINTTFRAME",
                "debrisstone",
                // Хвост каталога — корабельные снаряды из N-K81. Меш у них
                // был расписан заранее: `cProjCannonBall` (weapon.script:326)
                // и `cProjMortarBall` (`:328`), см. `proj_object`. Соседние
                // `PPOINTTKOR` (`:343`) и `DIMMORT2KOR` (`:386`) — `cProjNone`,
                // то есть выстрел без объекта, и в видимые не попадают.
                "NUCL2PKOR",
                "NUCL3MONO",
                // Обломок корабля из N-K81b: `cProjDebrisWood = 'debris_wood'`
                // (weapon.script:308, запись `:382`), объект
                // `data/objects/misc/pfx/debris_wood.prop`; раскладка на
                // объект стояла заранее (`proj_object`, `:164`).
                "debriswood",
                // Стрела в грунте из N-K94: `cProjArrowGround`
                // (`weapon.script:337`); раскладка на объект у клиента стояла
                // заранее, кирпич лишь завёл тип в каталог ядра.
                "STRELDEZ",
            ],
            "видимые снаряды каталога"
        );
    }

    #[test]
    fn trails_follow_the_catalog_not_the_shared_mesh() {
        use TrailKind::*;
        let w = World::new(1, Map::open(8, 8), Vec::new());
        let mut counts = [0; 4];
        for (i, wt) in w.weapons.iter().enumerate() {
            let Some(expected) = trail_kind(&wt.sid) else {
                continue;
            };
            let shot = world_with(i as u16, 0, V2::from_int(1, 2), V2::from_int(8, 2));
            assert_eq!(view(&shot)[0].trail, Some(expected));
            counts[expected as usize] += 1;
        }
        assert_eq!(counts, [9, 3, 1, 1]);
        assert_eq!(trail_kind("STRELA"), Some(Arrow));
        assert_eq!(trail_kind("OSTRELA"), Some(Ember));
        assert_eq!(trail_kind("PPOINTTFRAME"), Some(Pale));
        assert_eq!(trail_kind("NUCLMOSKOL"), Some(Fragment));
        assert_eq!(trail_kind("STRELDEZ"), None);
        assert_eq!(trail_kind("PUSSTRELA"), None);
        assert_eq!(trail_kind("unknown"), None);
    }

    fn proj(progress: f32, alive: bool, generation: u32) -> ProjectileView {
        ProjectileView {
            generation,
            alive,
            trail: Some(TrailKind::Pale),
            obj: ProjObject::Arrow,
            shape: ProjShape::Arrow,
            tangent: true,
            start: [0.0, 0.0],
            tower_start_y: None,
            burst: [10.0, 0.0],
            progress,
            height: 0.0,
            slope: 0.0,
            blast: 0.375,
            child_impact_fx: false,
            release: None,
        }
    }

    #[test]
    fn interp_lerps_progress_between_ticks() {
        let mut it = ProjInterp::new();
        it.resync(vec![proj(0.2, true, 0)]);
        it.push(vec![proj(0.4, true, 0)], &[]);
        let at = |a: f32| it.sample(0, a).expect("снаряд жив").pos[0];
        assert!((at(0.0) - 2.0).abs() < 1e-4);
        assert!((at(0.5) - 3.0).abs() < 1e-4);
        assert!((at(1.0) - 4.0).abs() < 1e-4);
    }

    fn launched(generation: u32, facing: (f32, f32)) -> ProjectileView {
        ProjectileView {
            height: 1.0,
            slope: 4.0,
            release: Some(ArrowRelease {
                owner: UnitId {
                    index: generation,
                    generation,
                },
                class: 0,
                facing,
                strike_seq: 0,
                root: None,
                local: arrow_anchor("archer"),
                start_y: MUZZLE_UNIT,
                slope: 5.0,
                offset: None,
                artillery: None,
            }),
            ..proj(0.05, true, generation)
        }
    }

    #[test]
    fn artillery_launches_use_their_own_rotated_points_and_keep_the_trajectory() {
        use super::super::{anim::StrikeHit, interp::Interp};
        use sim::weapon::*;
        for (sid, root, child, height, forward) in [
            ("howitzer", W_DIMMORT1, W_NUCL3M, 0.7125, 0.018),
            ("mortar", W_DIMMORT2NEW, W_NUCL3MONONEW, 0.4375, 0.095),
            ("multicannon", W_PSMPOINTT, W_PUSSTRELA, 0.8, 0.425),
            ("multicannon", W_PSMPOINTT, W_PUSSTRELA1, 0.8, 0.425),
            ("multicannon", W_PSMPOINTT, W_PUSSTRELA2, 0.8, 0.425),
        ] {
            let mut gun = sim::scenario::m1_classes().remove(1);
            gun.sid = sid.into();
            gun.weapon.as_mut().unwrap().weapon_type = root;
            let from = V2::from_int(8, 8);
            let mut w = world_with(
                child,
                sim::class::KIND_CANNONBALL,
                from,
                V2::from_int(26, 8),
            );
            w.classes.push(gun);
            let owner = w.spawn(0, 0, from);
            w.projectiles[0].owner = Some(Target::Unit(owner));
            w.projectiles[0].fuse -= 1;
            let mut hit = StrikeHit {
                id: owner,
                slot: 0,
                class: 0,
                x: 8.,
                y: 8.,
                at: 0.,
                muzzle_local: None,
                weapon_slot: 0,
                strike_seq: 1,
                facing: (1., 0.),
            };
            for facing in [(1., 0.), (0., 1.), (-1., 0.), (0., -1.)] {
                hit.facing = facing;
                let mut shots = view(&w);
                let expected = shots[0].sample(&shots[0], 1.).pos;
                let mut interp = ProjInterp::new();
                interp.confirm_artillery_births(&mut shots, &[hit], &w);
                interp.push(shots, &[]);
                interp.anchor_births(&Interp::new(), None, |_, _| 3.);
                let start = interp.sample(0, 0.).unwrap().pos;
                let target = [
                    8. + forward * facing.0,
                    3. + height,
                    8. + forward * facing.1,
                ];
                for (v, t) in start.into_iter().zip(target) {
                    assert!((v - t).abs() < 1e-5, "{sid} {child} {facing:?} {start:?}");
                }
                assert_eq!(interp.sample(0, 1.).unwrap().pos, expected);
            }
        }
    }

    #[test]
    fn cannon_birth_joins_trajectory_after_one_interval() {
        let mut born = launched(7, (0.0, -1.0));
        born.release.as_mut().unwrap().local = [0., 0.5625, -0.4];
        born.release.as_mut().unwrap().artillery = Some((Artillery::Cannon(0), born.progress));
        let expected = born.sample(&born, 1.0).pos;
        let mut interp = ProjInterp::new();
        interp.push(vec![born], &[]);
        interp.anchor_births(&super::super::interp::Interp::new(), None, |x, z| x + z);
        let start = interp.sample(0, 0.).unwrap().pos;
        assert!((start[0] - born.start[0]).abs() < 1e-5);
        assert!((start[2] - born.start[1] + 0.4).abs() < 1e-5);
        assert!((start[1] - born.start[0] - born.start[1] - 0.5625).abs() < 1e-5);
        assert_eq!(interp.sample(0, 1.).unwrap().pos, expected);
        assert!(interp.take_births().is_empty());
        born.progress += 0.05;
        interp.push(vec![born], &[]);
        assert_eq!(
            interp.sample(0, 1.).unwrap().pos,
            born.sample(&born, 1.).pos
        );
    }

    #[test]
    fn cannon_birth_uses_displayed_pose_only_for_matching_strike() {
        let mut world = World::new(1, Map::open(8, 8), sim::scenario::m1_classes());
        world.spawn(0, 0, V2::from_int(2, 1));
        let mut units = super::super::view_units(&world);
        let mut unit_interp = super::super::interp::Interp::new();
        unit_interp.resync(units.clone());
        units[0].x = 4.0;
        units[0].strike_seq = 1;
        unit_interp.push(units.clone());
        unit_interp.facing[0] = 0.0;

        let mut born = launched(1, (1.0, 0.0));
        let release = born.release.as_mut().unwrap();
        release.owner = units[0].id;
        release.class = units[0].class;
        release.strike_seq = 1;
        release.root = Some((4.0, 1.0));
        release.local = [0.0, 0.5625, -0.4];
        release.artillery = Some((Artillery::Cannon(0), born.progress));

        // Interp::pos показывает точную позицию тика удара без lerp.
        // При чужом strike_seq остаются корень и направление самого выстрела.
        for (seq, expected) in [(1, [4.0, 0.5625, 0.6]), (2, [4.4, 0.5625, 1.0])] {
            unit_interp.curr[0].strike_seq = seq;
            let mut interp = ProjInterp::new();
            interp.push(vec![born], &[]);
            interp.anchor_births(&unit_interp, Some(0.5), |_, _| 0.0);
            let actual = interp.sample(0, 0.0).unwrap().pos;
            for (a, b) in actual.into_iter().zip(expected) {
                assert!((a - b).abs() < 1e-5);
            }
            assert_eq!(
                interp.sample(0, 1.0).unwrap().pos,
                born.sample(&born, 1.0).pos
            );
        }
    }

    #[test]
    fn arrow_birth_anchor_rotates_and_decays_to_original_impact() {
        for (facing, expected) in [
            ((0., -1.), [0., 0.85, -0.35]),
            ((1., 0.), [0.35, 0.85, 0.]),
            ((0., 1.), [0., 0.85, 0.35]),
        ] {
            let mut it = ProjInterp::new();
            it.push(vec![launched(1, facing)], &[]);
            it.anchor_births(&super::super::interp::Interp::new(), None, |_, _| 0.0);
            let s = it.sample(0, 0.0).unwrap();
            for (a, b) in s.pos.into_iter().zip(expected) {
                assert!((a - b).abs() < 1e-6);
            }
            assert_eq!(s.base_pos[0], 0.5);
            let d = it.curr[0].release.unwrap().offset.unwrap();
            assert_eq!(
                s.dir,
                normalize([10. - 2. * d[0], 5. - 2. * d[1], -2. * d[2]])
            );
            assert_eq!(it.take_births().len(), 1);
            assert_eq!(it.take_births().len(), 0);
            let end = ProjectileView {
                progress: 1.,
                height: IMPACT_H,
                slope: -5.,
                ..proj(1., true, 1)
            };
            let first = it.sample(0, 1.).unwrap();
            it.push(vec![end], &[]);
            assert_eq!(it.sample(0, 0.).unwrap(), first);
            let final_sample = it.sample(0, 1.).unwrap();
            assert_eq!(final_sample.pos[0], 10.);
            assert!((final_sample.pos[1] - IMPACT_H).abs() < 1e-6);
            assert_eq!(final_sample.pos[2], 0.);
            assert_eq!(final_sample.dir, normalize([10., -5., 0.]));
            assert!(it.take_births().is_empty());
            it.push(vec![launched(2, (1., 0.))], &[]);
            it.anchor_births(&super::super::interp::Interp::new(), None, |_, _| 0.0);
            assert_eq!(it.bursts.len(), 1);
            assert_eq!(it.take_births().len(), 1);
        }
    }

    #[test]
    fn volley_release_matches_confirmed_strike_tick() {
        let actor = importer::find_game_dir(None).ok().map(|dir| {
            importer::acl::AnimBinder::load(&dir)
                .object("archer")
                .expect("archer actor")
        });
        // Первое изменение strike_seq в archer_volley_sized (seed 7)
        // с учётом подготовки атаки в ядре.
        for (size, expected_tick) in [(1, 89), (60, 77)] {
            let replay = sim::scenario::archer_volley_sized(size, 100, 7);
            let mut first = None;
            let mut previous = Vec::new();
            let mut animator = super::super::anim::Animator::new();
            if let Some(actor) = &actor {
                let frames = actor.cycles.iter().map(|c| c.end).max().unwrap_or(0) + 1;
                let (cycles, _) =
                    super::super::anim::resolve_cycles("archer", &actor.cycles, frames, 30);
                let (states, _) = super::super::aclplay::ClassStates::compile(actor);
                animator.install_class(sim::scenario::CLASS_ARCHER, cycles);
                animator.install_states(sim::scenario::CLASS_ARCHER, states);
            }
            let mut projectiles = ProjInterp::new();
            replay.run_with(|_, w| {
                let units = super::super::view_units(w);
                animator.advance(0.05);
                animator.on_tick_with_world(&previous, &units, Some(w));
                let hits = animator.take_hits();
                projectiles.push(view(w), &impacts(w));
                for p in &projectiles.curr {
                    if let Some(r) = p.release.filter(|r| r.offset.is_none()) {
                        first.get_or_insert(w.tick);
                        assert!(hits.iter().any(|h| h.id == r.owner));
                        if actor.is_some() {
                            assert_eq!(
                                animator
                                    .sample(r.owner.index as usize, r.class)
                                    .unwrap()
                                    .start,
                                148,
                                "release on ACL after-frame at tick {}",
                                w.tick
                            );
                        }
                        assert_ne!(
                            previous[r.owner.index as usize].strike_seq,
                            units[r.owner.index as usize].strike_seq
                        );
                    }
                }
                projectiles.anchor_births(&super::super::interp::Interp::new(), None, |_, _| 0.0);
                previous = units;
            });
            println!("archer volley size={size}, first release world.tick={first:?}");
            assert_eq!(first, Some(expected_tick));
        }
    }

    #[test]
    fn arrow_resync_and_skipped_tick_do_not_restart_launch() {
        let mut it = ProjInterp::new();
        let birth = launched(1, (1., 0.));
        it.push(vec![birth], &[]);
        it.anchor_births(&super::super::interp::Interp::new(), None, |_, _| 0.0);
        let first = it.sample(0, 1.).unwrap();
        it.push(vec![proj(0.1, true, 1)], &[]);
        assert_eq!(it.sample(0, 0.).unwrap(), first);
        it.resync(vec![birth]);
        assert_eq!(it.sample(0, 0.).unwrap().pos, [0.5, 1., 0.]);
        assert!(it.take_births().is_empty());
        assert!(it.curr[0].release.is_none());
    }

    #[test]
    fn fresh_projectile_snaps_without_lerp() {
        let mut it = ProjInterp::new();
        it.resync(vec![proj(0.9, true, 0)]);
        // Слот переиспользован новым снарядом: не лететь назад от чужой дуги.
        it.push(vec![proj(0.1, true, 1)], &[]);
        assert!((it.sample(0, 0.5).expect("жив").pos[0] - 1.0).abs() < 1e-4);
    }

    #[test]
    fn burst_recorded_where_projectile_vanished() {
        let mut it = ProjInterp::new();
        it.resync(vec![proj(1.0, true, 0)]);
        it.push(vec![proj(0.0, false, 0)], &[]);
        assert_eq!(it.bursts.len(), 1);
        let b = it.bursts[0];
        assert_eq!((b.x, b.y), (10.0, 0.0));
        assert!(b.arrow && (b.radius - 0.375).abs() < 1e-6);
        assert!(it.sample(0, 0.5).is_none(), "мёртвый слот не рисуется");
    }

    #[test]
    fn slot_reuse_counts_as_burst() {
        let mut it = ProjInterp::new();
        it.resync(vec![proj(1.0, true, 0)]);
        it.push(vec![proj(0.05, true, 1)], &[]);
        assert_eq!(it.bursts.len(), 1, "старое поколение разорвалось");
    }

    #[test]
    fn impacts_match_old_generation_per_tick_and_keep_slot_order() {
        let mut w = World::new(1, Map::open(32, 32), Vec::new());
        let hit = |source, x| sim::projectile::ProjectileImpact {
            source,
            at: V2::from_int(x, 4),
            weapon: W_STRELA,
            collision_tag: sim::map::TAG_NONE,
            media: sim::class::EXPLMEDIA_GRASS,
        };
        let mut it = ProjInterp::new();
        it.resync(vec![proj(0.8, true, 7), proj(0.5, true, 3)]);
        // В первом тике оба исчезли, слот 0 уже занят поколением 8.
        // События идут в обратном порядке, примеси не должны менять центры.
        w.projectile_impacts = vec![
            hit(Some((1, 3)), 6),
            hit(Some((0, 7)), 2),
            hit(Some((0, 8)), 12),
            hit(Some((5, 7)), 13),
            hit(None, 14),
        ];
        it.push(vec![proj(0.1, true, 8)], &impacts(&w));
        assert_eq!(it.curr[0].burst, [10.0, 0.0]);
        // Второй тик того же кадра. Мгновенный разрыв не заменяет
        // отсутствующее событие слота и не порождает отдельную вспышку.
        w.projectile_impacts = vec![hit(None, 15), hit(Some((0, 7)), 16)];
        it.push(vec![], &impacts(&w));
        assert_eq!(
            it.bursts
                .iter()
                .map(|b| (b.key, b.x, b.y))
                .collect::<Vec<_>>(),
            [(0, 2.0, 4.0), (1, 6.0, 4.0), (2, 10.0, 0.0)]
        );
        assert_eq!(it.take_births().len(), 1);
    }

    #[test]
    fn resync_does_not_harvest_bursts() {
        let mut it = ProjInterp::new();
        it.resync(vec![proj(1.0, true, 0)]);
        it.resync(vec![proj(0.0, false, 0)]);
        assert!(it.bursts.is_empty(), "снапшот-замена мира — не взрыв");
    }

    #[test]
    fn bursts_age_and_expire() {
        let mut it = ProjInterp::new();
        it.resync(vec![proj(1.0, true, 0)]);
        it.push(vec![proj(0.0, false, 0)], &[]);
        it.age_bursts(BURST_SECS * 0.5);
        assert_eq!(it.bursts.len(), 1);
        it.age_bursts(BURST_SECS * 0.6);
        assert!(it.bursts.is_empty());
    }

    /// Мёртвый слот держит индексацию и не даёт ни выборки, ни вспышки.
    #[test]
    fn dead_slots_keep_indices() {
        let mut w = World::new(1, Map::open(32, 32), Vec::new());
        w.projectiles.push(Projectile {
            generation: 7,
            alive: false,
            weapon: W_STRELA,
            owner: None,
            owner_player: 0,
            owner_damage: 0,
            kind: KIND_ARROW,
            target: None,
            start: V2::from_int(0, 0),
            dest: V2::from_int(1, 1),
            start_y: sim::Fx::ZERO,
            dest_y: sim::Fx::ZERO,
            fuse: 0,
        });
        let snap = view(&w);
        assert_eq!(snap.len(), 1);
        assert!(!snap[0].alive && snap[0].generation == 7);
    }
}
