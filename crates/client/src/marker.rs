//! Мировые маркеры приказов: стрелка «идти сюда» (`misc/movearrow`).
//!
//! В оригинале это НЕ элемент интерфейса, а игровой объект из пула:
//! `_control_CreateMoveArrow` (`control.script:411-418`) создаёт
//! `misc/movearrow` в точке под курсором и запускает состояние `Initial`;
//! объект неигровой, без коллизии, режим анимации `aamPlayOnce`, а по
//! `OnEndFrameReached` возвращается в пул (`movearrow.inc/onendframereached.inc:4-6`).
//! Поэтому и у нас это меш в мире, а не UI-узел.
//!
//! Когда рождается — решает чистая [`client::logic::orders::spawns_move_arrow`]
//! (ветка «идти на землю» без Shift, `onmousedown.inc:863-871`); здесь только
//! показ.
//!
//! Флажок точки сбора (`misc/rallypoint`, спека worldhud §6.2) — тот же приём:
//! настоящий объект игры, а не элемент интерфейса. `ShowRallyPoints`
//! (`showrallypoints.inc:1-49`) пересобирает флажки каждый раз, когда меняется
//! выделение, и ставит их в `(TObj.rallyx, 0, TObj.rallyy)` ВЫДЕЛЕННЫХ зданий —
//! по флажку на КАЖДОЕ (`:18-31`). Выделенных зданий у нас теперь тоже
//! несколько ([`crate::input::SelRes::buildings`]), поэтому флажков столько
//! же. Эффект `_misc_CreateEffectZTest(goHnd, False)`
//! (`misc.script:673-681`) рисует его ПОВЕРХ рельефа и зданий — у нас это
//! `depth_bias` материала.

use crate::{GameDirRes, GameEnt};
use bevy::asset::RenderAssetUsages;
use bevy::image::{CompressedImageFormats, ImageSampler, ImageType};
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use client::vat::to_world;

/// Высота маркера над землёй, тайлы. У оригинала стрелка ложится на рельеф
/// (`OffsetCollideOption = ocoTerrainWater`, `movearrow.prop:48`).
/// Зазор от z-fight отсчитываем от поверхности. Слой выше
/// подсветки клеток (0.03) и диска-фолбэка (0.04) из `scene.rs`.
const Y_ARROW: f32 = 0.06;

#[cfg(test)]
mod terrain_tests;

/// Кадры анимации стрелки: `movearrow.aaf:3` — `"idle",1,23`, а `Initial`
/// стартует с кадра 0 (`movearrow.inc/initial.inc:16`), то есть проигрывается
/// 0..=23. При `Interval = 33` мс (`movearrow.actor:34`) это ≈0.79 с.
const ARROW_CYCLE: &str = "idle";

/// Запечённые кадры маркера: меш на кадр (кадров два десятка, а живых
/// стрелок на экране единицы — дешевле, чем морф на GPU).
struct ArrowAssets {
    frames: Vec<Handle<Mesh>>,
    material: Handle<StandardMaterial>,
    fps: f32,
}

struct LiveArrow {
    ent: Entity,
    age: f32,
    frame: usize,
}

#[derive(Resource, Default)]
pub struct MarkerRes {
    /// Точки, в которых кадром раньше отдали приказ «идти на землю».
    pending: Vec<(f32, f32)>,
    arrow: Option<ArrowAssets>,
    /// Модель уже пробовали грузить (второй раз не пытаемся: без копии игры
    /// маркера просто нет).
    tried: bool,
    live: Vec<LiveArrow>,
    /// Флажки точек сбора: по одному на выделенное здание с точкой
    /// (`showrallypoints.inc:18-31` создаёт флажок КАЖДОМУ). Пул растёт до
    /// максимума, который понадобился, лишние прячутся — пересоздавать меш
    /// каждый кадр, как оригинал пересоздаёт объекты, незачем.
    rally: Vec<Entity>,
    /// Меш и материал флажка — грузятся один раз, дальше клонируются в пул.
    rally_assets: Option<(Handle<Mesh>, Handle<StandardMaterial>)>,
    rally_tried: bool,
}

impl MarkerRes {
    /// Поставить маркер «идти сюда» в мировой точке приказа.
    #[cfg(test)]
    pub(crate) fn pending_arrows(&self) -> &[(f32, f32)] {
        &self.pending
    }

    pub fn move_arrow(&mut self, at: (f32, f32)) {
        self.pending.push(at);
    }
}

/// Загрузка `misc/movearrow` из копии игры: меш на кадр + материал
/// (`materials/misc/movearrow.dds`, `BlendingMode = bmTransparency`,
/// `misc.mat:32-36`).
fn load_arrow(
    dir: &std::path::Path,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Option<ArrowAssets> {
    let model = importer::load_model(dir, importer::RACE_MISC, "movearrow")
        .map_err(|e| warn!("маркер movearrow не загрузился ({e:#}) — приказ без стрелки"))
        .ok()?;
    // Масштаб — свой у объекта: у `movearrow` секции нет, поэтому шаблонные
    // 0.5 из `ref/refmisc.prop:211-213` (`docs/spec/model-scale.md` §4.1).
    let scale = model.scale.xyz;
    // Цикл `idle` задаёт последний кадр, старт — нулевой (initial.inc:16).
    let last = model
        .cycles
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case(ARROW_CYCLE))
        .map(|c| c.end as usize)
        .unwrap_or(model.frame_count().saturating_sub(1))
        .min(model.frame_count().saturating_sub(1));
    let frames = (0..=last)
        .map(|f| {
            let positions: Vec<[f32; 3]> = model.frames[f]
                .iter()
                .map(|p| to_world(*p, scale))
                .collect();
            let normals = importer::smooth_normals(&positions, &model.indices);
            let mut mesh = Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::RENDER_WORLD,
            );
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
            mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, model.uvs.clone());
            mesh.insert_indices(Indices::U32(model.indices.clone()));
            meshes.add(mesh)
        })
        .collect::<Vec<_>>();
    if frames.is_empty() {
        warn!("маркер movearrow: в модели нет кадров — приказ без стрелки");
        return None;
    }

    let texture = model.texture_path.as_ref().and_then(|path| {
        let bytes = std::fs::read(path)
            .map_err(|e| warn!("movearrow: текстура {} не читается: {e}", path.display()))
            .ok()?;
        let image = Image::from_buffer(
            &bytes,
            ImageType::Extension("dds"),
            CompressedImageFormats::all(),
            true,
            ImageSampler::Default,
            RenderAssetUsages::RENDER_WORLD,
        )
        .map_err(|e| {
            warn!(
                "movearrow: текстура {} не декодируется: {e}",
                path.display()
            )
        })
        .ok()?;
        Some(images.add(image))
    });
    let material = materials.add(StandardMaterial {
        base_color_texture: texture,
        // Маркер — интерфейсный знак: он не должен темнеть в тени и менять
        // тон от времени суток, поэтому unlit, а не PBR.
        unlit: true,
        alpha_mode: AlphaMode::Blend,
        double_sided: true,
        cull_mode: None,
        ..default()
    });
    Some(ArrowAssets {
        frames,
        material,
        // У `.oss` fps лежит в файле; актёр задаёт Interval = 33 мс
        // (`movearrow.actor:34`), то есть те же 30 кадров в секунду.
        fps: model.fps.max(1) as f32,
    })
}

/// `DefaultRollAngle = 45` (`rallypoint.prop:18-30`) — поворот вокруг
/// ВЕРТИКАЛИ, а не наклон: у оригинала «roll» объекта разворачивает его в
/// плоскости земли (`VectorRotateY`, та же ось, что у габарита в
/// [`client::logic::worldhud`]). Флажку он нужен, чтобы полотнище смотрело в
/// камеру, а не ребром.
const RALLY_ROLL_DEG: f32 = 45.0;

/// Флажок рисуется поверх геометрии (`ZTest = False`): в Bevy это смещение
/// глубины, и оно должно быть заведомо больше любой сцены.
const RALLY_DEPTH_BIAS: f32 = 1.0e6;

/// Флажок точки сбора у выделенного здания: создаётся один раз, дальше только
/// переезжает и гаснет. Модель — `misc/rallypoint`, материал с эмиссией 0.5
/// (`misc.mat:6-25`), поэтому unlit.
fn load_rally(
    dir: &std::path::Path,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Option<(Handle<Mesh>, Handle<StandardMaterial>)> {
    let model = importer::load_model(dir, importer::RACE_MISC, "rallypoint")
        .map_err(|e| warn!("флажок rallypoint не загрузился ({e:#}) — точки сбора не видно"))
        .ok()?;
    let frame = model.frames.first()?;
    // `DefaultScale = 0.0525` (`misc/rallypoint.prop:19-21`) — своё число
    // объекта, а не доля от масштаба солдата.
    let positions: Vec<[f32; 3]> = frame
        .iter()
        .map(|p| to_world(*p, model.scale.xyz))
        .collect();
    let normals = importer::smooth_normals(&positions, &model.indices);
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, model.uvs.clone());
    mesh.insert_indices(Indices::U32(model.indices.clone()));
    let texture = model.texture_path.as_ref().and_then(|path| {
        let bytes = std::fs::read(path).ok()?;
        let image = Image::from_buffer(
            &bytes,
            ImageType::Extension("dds"),
            CompressedImageFormats::all(),
            true,
            ImageSampler::Default,
            RenderAssetUsages::RENDER_WORLD,
        )
        .map_err(|e| warn!("rallypoint: текстура не декодируется: {e}"))
        .ok()?;
        Some(images.add(image))
    });
    let material = StandardMaterial {
        base_color_texture: texture,
        unlit: true,
        alpha_mode: AlphaMode::Blend,
        double_sided: true,
        cull_mode: None,
        depth_bias: RALLY_DEPTH_BIAS,
        ..default()
    };
    Some((meshes.add(mesh), materials.add(material)))
}

/// Поля совпадают с water_mesh. На их сухой кромке дно выступает
/// над гладью. Во впадине без поля высота не ограничена снизу.
fn marker_pos(
    terrain: &crate::camera::Terrain,
    map: Option<&sim::Map>,
    (x, z): (f32, f32),
) -> Vec3 {
    let mut at = terrain.anchor(x, z, 0.);
    if let Some(level) = map.and_then(|m| crate::render::water::water_level_at(m, x, z)) {
        at.y = at.y.max(level);
    }
    at.y += Y_ARROW;
    at
}

/// Показ флажка точки сбора выделенного здания.
///
/// ДОЛГ (спека `worldhud.md` §6.2, п. 3): `ShowRallyPoints` ставит флажок не
/// только зданиям, но и ВОДНЫМ отрядам — по `TObj.brally` ПЕРВОГО юнита
/// каждого выделенного отряда, у которого `_squad_IsWaterSquad`
/// (`showrallypoints.inc:33-46`). У нас этого нет: подсистемы транспортов
/// (кораблей с точкой высадки) в клиенте пока не существует вовсе, показывать
/// нечему. Появятся корабли — сюда добавится второй обход, по отрядам.
///
/// Флажок стоит у КАЖДОГО выделенного подходящего здания
/// (`showrallypoints.inc:18-31`): выделение зданий у нас множественное
/// ([`crate::input::SelRes::buildings`]), пул флажков растёт под него.
#[allow(clippy::too_many_arguments)] // системе нужны три Assets и папка игры
pub fn sync_rally(
    mut commands: Commands,
    net: Option<Res<crate::game::NetRes>>,
    game_dir: Res<GameDirRes>,
    game: Res<crate::game::Game>,
    sel: Res<crate::input::SelRes>,
    mut res: ResMut<MarkerRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut q: Query<(&mut Transform, &mut Visibility)>,
) {
    // Точка сбора живого выделенного здания — и только там, где она вообще
    // бывает (`bcansetrally`, unit.script:583-591): у шахты и у здания с
    // наймом. У стены и дома поле `rally` в ядре тоже есть (точка выхода), но
    // флажка над ними оригинал не рисует. Плюс `TObj.brally`: пока игрок
    // точку не ставил, флажка нет и у казармы (`showrallypoints.inc:22`).
    let want: Vec<(f32, f32)> = sel
        .buildings
        .iter()
        .filter_map(|id| {
            game.buildings
                .get(id.index as usize)
                .filter(|b| {
                    b.id == *id
                        && client::logic::worldhud::shows_rally_flag(
                            true,
                            b.alive,
                            b.can_rally,
                            b.rally_set,
                        )
                })
                .map(|b| b.rally)
        })
        .collect();
    if !want.is_empty() && !res.rally_tried {
        res.rally_tried = true;
        res.rally_assets = game_dir
            .0
            .as_deref()
            .and_then(|dir| load_rally(dir, &mut meshes, &mut materials, &mut images));
    }
    let Some(assets) = res.rally_assets.clone() else {
        return;
    };
    let map = net.as_deref().and_then(|n| n.world()).map(|w| &w.map);
    for (i, &point) in want.iter().enumerate() {
        let tf = Transform::from_translation(marker_pos(&game.terrain, map, point))
            .with_rotation(Quat::from_rotation_y(RALLY_ROLL_DEG.to_radians()));
        if let Some(&entity) = res.rally.get(i) {
            if let Ok((mut old, mut vis)) = q.get_mut(entity) {
                *old = tf;
                *vis = Visibility::Visible;
            }
        } else {
            // Команды попадут в Query только после apply_deferred.
            let e = commands
                .spawn((
                    GameEnt,
                    NotShadowCaster,
                    Mesh3d(assets.0.clone()),
                    MeshMaterial3d(assets.1.clone()),
                    tf,
                    Visibility::Visible,
                ))
                .id();
            res.rally.push(e);
        }
    }
    for &entity in res.rally.iter().skip(want.len()) {
        if let Ok((_, mut vis)) = q.get_mut(entity) {
            *vis = Visibility::Hidden;
        }
    }
}

/// Рождение, проигрывание и уход маркеров.
#[allow(clippy::too_many_arguments)] // системе нужны три Assets и папка игры
pub fn sync_markers(
    mut commands: Commands,
    game: Res<crate::game::Game>,
    net: Option<Res<crate::game::NetRes>>,
    time: Res<Time>,
    game_dir: Res<GameDirRes>,
    mut res: ResMut<MarkerRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut mesh3d: Query<&mut Mesh3d>,
) {
    let pending: Vec<(f32, f32)> = res.pending.drain(..).collect();
    if !pending.is_empty() && !res.tried {
        res.tried = true;
        res.arrow = game_dir
            .0
            .as_deref()
            .and_then(|dir| load_arrow(dir, &mut meshes, &mut materials, &mut images));
    }
    let Some(arrow) = res.arrow.as_ref() else {
        return;
    };
    let (mesh0, material, fps) = (arrow.frames[0].clone(), arrow.material.clone(), arrow.fps);
    let map = net.as_deref().and_then(|n| n.world()).map(|w| &w.map);
    for at in pending {
        let ent = commands
            .spawn((
                GameEnt,
                // Маркер не отбрасывает тень: у оригинала это плоский
                // полупрозрачный знак на земле.
                NotShadowCaster,
                Mesh3d(mesh0.clone()),
                MeshMaterial3d(material.clone()),
                Transform::from_translation(marker_pos(&game.terrain, map, at)),
            ))
            .id();
        res.live.push(LiveArrow {
            ent,
            age: 0.0,
            frame: 0,
        });
    }

    let dt = time.delta_secs();
    let sheet: Vec<Handle<Mesh>> = res
        .arrow
        .as_ref()
        .map(|a| a.frames.clone())
        .unwrap_or_default();
    let mut done: Vec<Entity> = Vec::new();
    for live in res.live.iter_mut() {
        live.age += dt;
        let want = (live.age * fps).floor() as usize;
        if want >= sheet.len() {
            // `OnEndFrameReached` → объект возвращается в пул и гаснет.
            done.push(live.ent);
            continue;
        }
        if want != live.frame {
            live.frame = want;
            if let Ok(mut m) = mesh3d.get_mut(live.ent) {
                m.0 = sheet[want].clone();
            }
        }
    }
    if !done.is_empty() {
        res.live.retain(|l| !done.contains(&l.ent));
        for e in done {
            commands.entity(e).despawn();
        }
    }
}
