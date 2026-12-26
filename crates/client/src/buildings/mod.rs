//! Рендер зданий (M4): статические меши `.osm` из Steam-копии игрока.
//!
//! Здания не анимированы и не двигаются, поэтому VAT здесь не нужен: на
//! каждое здание мира — обычная сущность `(Mesh3d, MeshMaterial3d)`, меш и
//! материал класса печём один раз и переиспользуем (Bevy батчит одинаковые
//! пары сам). Оси — те же, что у юнитов (`client::vat::to_bevy`,
//! `(x,y,z) → (−x,z,y)`), а масштаб у каждого здания СВОЙ:
//! `scaleproperty.DefaultScale` из его `.prop`
//! (`docs/spec/model-scale.md`), потому что в оригинале нормализованных
//! мешей нет вовсе.
//!
//! Актёр здания перечисляет несколько мешей (стадии стройки `<sid>1..4`,
//! руины `<sid>_death*`) — импортёр берёт первый, то есть достроенное
//! здание; стадии стройки и руины появятся вместе с механикой стройки.
//!
//! Класс без модели (нет `.prop`/актёра в копии игры) отмечается как
//! неудачный и больше не пробуется: падать из-за ассетов клиенту нельзя.
//!
//! # Превью постановки
//!
//! Призрак — это ТО ЖЕ ЗДАНИЕ, что встанет по клику, только полупрозрачное:
//! оригинал буквально создаёт игровой объект здания у служебного игрока
//! `gc_playerind_misc` и таскает его за курсором (`player.script:200-218`,
//! спека `docs/spec/build-ghost.md`). Отсюда всё остальное: тот же меш, тот же
//! `DefaultRollAngle`, та же текстура, та же масть игрока, та же декаль
//! основания и та же тень; эффект `blink` меняет ровно две вещи — альфу
//! материала и «свет запрета» (`unit.script:6676-6801`).
//!
//! [`sync_build_preview`] рисует этого призрака под курсором —
//! и ТОЛЬКО в игровом режиме стройки крестьянином
//! ([`crate::unitpanel::PanelRes::placing`], у оригинала это
//! `gint_gui_pickedbldhnd`). У палитры РЕДАКТОРА превью нет вовсе: клик по
//! иконке запоминает три числа и взводит `gbool_editor_placeunits`
//! (`eventeditorcontrol.inc:33-50`), объект рождается сразу по протяжке ЛКМ
//! (`onmousemove.inc:66`), а до нажатия на экране не происходит ничего —
//! ни призрака, ни подсветки клеток, ни смены курсора (спека
//! `docs/spec/editor-parity.md` §7.1, §7.3).
//!
//! Подсветки клеток футпринта нет и в игровом режиме: единственное, что
//! оригинал умеет рисовать поверх земли, — глобальный серый оверлей коллизий
//! по клавише `Q` (`onshortcut.inc:509-514`), к выбранному зданию отношения не
//! имеющий. Вердикт «можно/нельзя» берётся ровно у ядра ([`place_ok`] поверх
//! [`sim::World::can_place_building`], без единственной проверки, которой у
//! оригинального `_misc_CanPlaceBuilding` нет, — цены); своей копии правил
//! размещения здесь нет и быть не должно.
//!
//! # «Резинка» стены
//!
//! [`sync_wall_preview`] рисует ломаную режима стены
//! ([`crate::unitpanel::PanelRes::wall`]): клетки считает ядро
//! ([`sim::wall::line_cells`] и [`sim::wall::sprites`] — чистые функции), меш
//! каждой берётся по её вариации (`<sid>_NN`), вердикт клетки — снова ядро
//! ([`place_ok`]). Сегменты — такие же призраки, как у
//! здания (та же ветка мигания, `miscext2.script:1076-1078`): текстурные и
//! полупрозрачные. Отклонённые клетки залиты «светом запрета»: `WriteWall`
//! пропускает их молча, и стена выходит дырявой (writewall.inc:37-38) — игрок
//! обязан видеть это ДО двойного клика.

//!
//! **Карта файла** (кирпич N-T2 — механическое дробление, поведение не
//! менялось): здесь общее — ресурсы, кэши и маркеры сущностей; система
//! синхронизации со списком зданий мира — [`sync`], куски здания (материал,
//! стадии, детали, декали) — [`parts`], жизнь узлов (анимированные дети,
//! леса, руины) — [`lifecycle`], загрузка меша и материала — [`mesh`],
//! призрак постановки — [`ghost`], «резинка» стены — [`wall`], прогрев
//! моделей вне потока кадра — [`warm`].

pub(crate) mod balloon;
mod buoy;
mod door;
mod ghost;
mod lifecycle;
mod mesh;
mod parts;
mod sync;
mod wall;
mod warm;

pub(crate) use ghost::*;
pub(crate) use lifecycle::*;
pub(crate) use mesh::*;
pub(crate) use parts::*;
pub(crate) use sync::*;
pub(crate) use wall::*;
pub(crate) use warm::*;

#[cfg(test)]
mod tests;

use crate::fow::FowRes;
use crate::game::{Game, NetRes};
use crate::render::{TeamTint, TintedMaterial};
use crate::{GameDirRes, GameEnt};
use bevy::asset::{AssetId, RenderAssetUsages};
use bevy::image::{CompressedImageFormats, ImageSampler, ImageType};
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use client::logic::buildplace;
use client::logic::construct;
use client::logic::detail::{self, DetailState};
use client::vat::to_world;
use sim::{Fx, V2};
use std::collections::HashMap;

/// Маска и освещение каждой части здания. Одна DDS может быть общей
/// у разных материалов. В ключе кэша храним точные биты двух RGB.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct BuildingSurface {
    team_mask: bool,
    light: Option<[[u32; 3]; 2]>,
}

impl BuildingSurface {
    fn from_model(model: &importer::UnitModel) -> Self {
        let light = model.material.as_ref().map(|material| {
            let [ambient, diffuse, _] = crate::render::light_products(&material.front);
            [ambient, diffuse].map(|v| v.truncate().to_array().map(f32::to_bits))
        });
        Self {
            team_mask: model.team_mask,
            light,
        }
    }

    fn apply(self, mut tint: TeamTint) -> TeamTint {
        if let Some(light) = self.light {
            tint.building_light =
                light.map(|rgb| Vec3::from_array(rgb.map(f32::from_bits)).extend(1.0));
        }
        tint
    }

    fn tint(self, color: u8) -> TeamTint {
        self.apply(TeamTint::new(color, self.team_mask))
    }

    fn ghost(self, color: u8) -> TeamTint {
        // Начальная maxalpha обоих режимов blink (unit.script:6695,6706).
        self.apply(TeamTint::ghost(color, self.team_mask, 0.5, Vec3::ZERO))
    }
}

/// Готовые ассеты класса зданий: меш и его диффузка. Материал здесь НЕ лежит:
/// он зависит ещё и от цвета владельца и от тумана, поэтому берётся из общего
/// кэша [`BuildingRes::mats`] (см. [`tinted`]).
#[derive(Clone)]
pub struct BuildingAssets {
    pub(super) mesh: Handle<Mesh>,
    /// Масштаб, запечённый в меш ворот, нужен также локальной створке.
    pub(super) scale: f32,
    /// Диффузка класса (None — материал не найден).
    pub(super) texture: Option<Handle<Image>>,
    /// Свет и маска покраски (`docs/spec/player-color.md` §5.1).
    pub(super) surface: BuildingSurface,
}

/// Живой слот здания в сцене: сущность корпуса, текущая
/// визуальная стадия и (для недостроя) сущность лесов. Класс и поза хранятся,
/// чтобы на сносе родить руину без обращения к уже исчезнувшему слоту мира.
struct Slot {
    pub(super) generation: u32,
    pub(super) entity: Entity,
    /// Цвет владельца, которым сейчас покрашен корпус: перекрашиваем на смене
    /// владельца (захват здания, `miscext.script:914-919`), и он же достаётся
    /// руине уже исчезнувшего здания.
    pub(super) color: u8,
    /// Стадия, которой сейчас соответствует меш корпуса (меняем меш только на
    /// смене стадии).
    pub(super) stage: importer::BuildStage,
    /// Леса недостроя: отдельная сущность поверх корпуса; None у готового.
    pub(super) scaffold: Option<Entity>,
    /// Анимированные дети `<actor>anim`/`anim2` (номер слота + сущность).
    /// `None` — их ещё НЕ создавали: у недостроя этих объектов в оригинале не
    /// существует вовсе ([`client::logic::detail`], `construction-visual.md`
    /// §11.2). `Some(пустой)` — создавали, но моделей у класса нет (так у
    /// большинства зданий и у турецкой мельницы): второй раз не ищем.
    pub(super) anims: Option<Vec<(u8, Entity)>>,
    door: Option<door::Door>,
    buoy: Option<Box<buoy::Buoy>>,
    pub(super) class: u16,
    pub(super) variation: u8,
    pub(super) built: bool,
    /// `Building::build_progress` последнего кадра: по нему решается, даёт ли
    /// смерть недостроя взрыв обломков (`world-effects.md` §3.3 — порог 0.5,
    /// `b/ontagstates.inc:309-311`). Слот мира к этому моменту уже пуст.
    pub(super) progress: f32,
    /// Мировая точка (тайлы): по ней рождается взрыв обломков уже исчезнувшего
    /// слота (`world-effects.md` §3.3). Разворот здесь не нужен — обломки руин
    /// ставит зеркало [`sync_ruins`] по записи ядра.
    pub(super) pos: (f32, f32),
}

/// Руина снесённого здания в СЦЕНЕ: зеркало записи ядра ([`sim::Ruin`]), а не
/// свой таймер (`docs/spec/world-effects.md` §3.2, `docs/design/nr1d-ruins.md`).
///
/// Стадию (`_death1` → `_death2`) и момент сноса считает ядро по ТИКАМ мира
/// ([`sim::ruins`], кирпич N-R1-d) — теми же тиками освобождаются клетки
/// футпринта, которые руина держит занятыми. Реального времени здесь поэтому
/// нет вовсе: на паузе, на другой скорости игры и после реджойна обломки
/// лежат ровно столько, сколько их клетки непроходимы.
struct Ruin {
    /// Запись ядра, которую отражает эта сущность ([`ruin_key`]).
    pub(super) key: RuinKey,
    /// Корень обломков. Держит декаль и при отсутствии меша `_death*`.
    pub(super) entity: Entity,
    /// Довесок `debris` (`<actor>_deathNa.mesh`, `ontagstates.inc:281-286`).
    pub(super) child: Option<Entity>,
    /// Стадия, которой сейчас соответствует меш ([`sim::ruins::STAGE_RUBBLE_0`]
    /// или [`sim::ruins::STAGE_RUBBLE_1`]).
    pub(super) stage: u8,
}

/// Ключ записи руины в срезе ядра: класс + якорная полуклетка.
///
/// Идентификатора у [`sim::Ruin`] нет, но пара уникальна, пока руина жива: её
/// футпринт остаётся занятым до `DeathStage2`, поэтому второе здание того же
/// класса на тот же якорь встать не может.
type RuinKey = (u16, (i32, i32));

fn ruin_key(r: &sim::Ruin) -> RuinKey {
    (r.class, r.anchor)
}

/// Вариация корпуса руины — всегда 0. `wallvariation` бывает только у стен и
/// ворот ([`sim::wall::variation`]), а им ядро руин не заводит вовсе: `bwall`
/// стоит и у ворот (`unit.script:2258-2283` — обе ветки под одним `case`),
/// поэтому [`sim::ruins::total_ticks`] возвращает им 0 и клетки освобождаются
/// в тик смерти.
const RUIN_VARIATION: u8 = 0;

/// Что рисуется у стадии руины: корпус (меш + материал) и довесок-обломки.
type RuinVisual = (
    Handle<Mesh>,
    Handle<TintedMaterial>,
    Option<(Handle<Mesh>, Handle<TintedMaterial>)>,
);

/// Сущности зданий по слотам `World::buildings` + кэш моделей по классу.
#[derive(Resource, Default)]
pub struct BuildingRes {
    /// Слот мира → живой слот сцены. Поколение ловит «снесли и поставили другое
    /// в тот же слот» за один кадр.
    ents: Vec<Option<Slot>>,
    /// Руины снесённых зданий (живут своим сроком после исчезновения слота).
    ruins: Vec<Ruin>,
    /// (класс, вариация) → ассеты готового здания; None — модель не загрузилась.
    ///
    /// Вариация — это `obj.wallvariation`: у сегмента стены модель зависит от
    /// излома ломаной (`eurswa_01` … `_13`), у ворот — от спрайта базового
    /// сегмента (`_14` … `_17`). Справочник ядра ключуется голым sid, поэтому
    /// номер живёт у ЭКЗЕМПЛЯРА и приезжает в [`client::logic::BuildingView`].
    models: HashMap<(u16, u8), Option<BuildingAssets>>,
    /// (класс, ВАРИАЦИЯ, стадия недостроя/руин) → корпус стадии + леса/обломки;
    /// None — меш варианта в актёре не нашёлся (тогда откат на готовый меш).
    ///
    /// Вариация в ключе нужна стенам: у каждого излома свой актёр
    /// (`eurswa_01.prop` → `LODActorName = eurswa_v1`, `eurswa_07` →
    /// `eurswa_turnmirror`), и стадии в нём свои — `eurswa_v11`, `eurswa_v12`.
    stage_models: HashMap<(u16, u8, importer::BuildStage), Option<StageAssets>>,
    /// Класс → ДЕТАЛИЗАЦИЯ готового здания: тот же ребёнок, что носит леса, но
    /// с мешем `<actor>a.mesh` и материалом `detail`
    /// (`building.inc/ontagstates.inc:117-127`). Это мешки, бочка, доски и
    /// камни у мельницы на `obs.18.building.png` — без него здание голое.
    details: HashMap<u16, Option<ChildAssets>>,
    /// (класс, номер детали 0/1) → анимированный ребёнок `<actor>anim`/`anim2`;
    /// None — такого объекта в игре нет.
    anims: HashMap<(u16, u8), Option<AnimAssets>>,
    /// Общие кадры створок для всех направлений ворот одной модели.
    doors: HashMap<&'static str, Option<door::DoorAssets>>,
    buoy: std::sync::OnceLock<Option<buoy::BuoyAssets>>,
    /// Класс → наземная декаль (вытоптанное пятно под зданием).
    decals: HashMap<u16, Option<DecalAssets>>,
    /// Материалы по диффузке, цвету владельца, маске и свету. У оригинала
    /// `custColor` — uniform ОБЪЕКТА, у нас статический меш красится
    /// материалом, поэтому на каждый живой цвет заводится свой хэндл.
    mats: HashMap<TintKey, Handle<TintedMaterial>>,
    /// Состояние превью постановки (живёт столько же, сколько матч).
    preview: Preview,
    /// Конвейер прогрева моделей вне потока кадра (N-P21).
    warm: warm::Warm,
}

/// Ключ материала здания: всё, от чего он зависит. Тумана в ключе НЕТ: он
/// бинарный (`docs/spec/fog-of-war.md` §5), и постройка в темноте не тонируется,
/// а не рисуется вовсе.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct TintKey {
    pub(super) texture: Option<AssetId<Image>>,
    pub(super) color: u8,
    pub(super) surface: BuildingSurface,
}

/// Ассеты одной визуальной стадии: корпус (меш+материалы) и опциональный
/// довесок-леса/обломки (меш + одноцветный материал с текстурой scaffold/debris).
#[derive(Clone)]
struct StageAssets {
    pub(super) body: BuildingAssets,
    pub(super) child: Option<ChildAssets>,
}

/// Леса/обломки: меш + диффузка (без памятного тона — довесок вторичен).
/// Материал берётся из того же кэша, что у корпуса: у оригинала перекраска
/// РЕКУРСИВНА и доходит до ребёнка, но `a` каждый решает по СВОЕМУ материалу
/// (`misc.script:5072-5081`), а у лесов и обломков это `tfDefault` — то есть
/// цвет до них доезжает, а красить нечего.
#[derive(Clone)]
struct ChildAssets {
    pub(super) mesh: Handle<Mesh>,
    pub(super) texture: Option<Handle<Image>>,
    pub(super) surface: BuildingSurface,
}

/// Анимированная деталь здания: подъёмник золотой шахты, колесо копра
/// угольной, ЛОПАСТИ МЕЛЬНИЦЫ. В оригинале это скелетная `.oss` с единственным
/// циклом `idle` в режиме `aamLoop`, которую движок крутит всегда
/// (`eurgolanim.prop:28-29`); своей «стойки» у детали нет, поэтому и у нас она
/// просто идёт по кругу.
///
/// Существует такой ребёнок ТОЛЬКО у достроенного здания — его создаёт скрипт в
/// кадр завершения стройки (`ontagstates.inc:129-132`); решение о жизни, показе
/// и вращении — [`client::logic::detail`].
///
/// Кадры печём мешами: деталей на карте единицы, а вершин в них 109 и 1012 —
/// поднимать ради них весь VAT-тракт крауд-рендера незачем.
#[derive(Clone)]
struct AnimAssets {
    /// Меш на кадр цикла (кадры `idle` из `.aaf`).
    pub(super) frames: Vec<Handle<Mesh>>,
    pub(super) texture: Option<Handle<Image>>,
    pub(super) surface: BuildingSurface,
}

/// Наземная декаль здания: квад и его диффузка.
#[derive(Clone)]
struct DecalAssets {
    pub(super) mesh: Handle<Mesh>,
    pub(super) material: Handle<StandardMaterial>,
    /// Локальный сдвиг пятна относительно центра здания, тайлы.
    pub(super) offset: Vec2,
    /// Доворот пятна относительно разворота здания, радианы.
    pub(super) angle: f32,
}

/// Здание в сцене (для отладки и будущего выделения).
#[derive(Component)]
pub struct BuildingEnt;

/// Обратная ссылка «корпус → слот здания»: по ней курсор пикает цель ПО МЕШУ,
/// а не по прямоугольнику футпринта на земле. Разница видна на любом высоком
/// здании: точка под курсором, наведённым на крышу, лежит на земле ЗА зданием
/// (спека `docs/spec/input-cursors.md` §3.4).
#[derive(Component, Clone, Copy)]
pub struct BuildingRef(pub sim::BuildingId);

/// Леса недостроя (и обломки руин): дочерняя сущность корпуса. Наследует его
/// трансформ и видимость, поэтому позицию/туман отдельно не ведём.
#[derive(Component)]
pub struct ScaffoldEnt;
