//! Рендер снарядов: стрелы, ядра и вспышка разрыва в точке `burst`.
//!
//! Геометрия и физика полёта живут в [`client::logic::projectiles`] (чистая
//! логика, покрыта тестами) — здесь только сущности Bevy. Модель ведения та же,
//! что у трупов ([`crate::scene::sync_corpses`]): слот `World::projectiles` →
//! сущность, снимки prev/curr держит интерполятор, кадр рисует
//! lerp(prev, curr, alpha).
//!
//! Меш и масштаб снаряда — НАСТОЯЩИЕ, из копии игрока
//! (`client::logic::projectiles::load_proj_model`): объект выбирается по
//! `projbasename` типа снаряда (`weapon.script:316-391`), геометрия —
//! `data/actors/pfx/projectile/proj*.osm` (статика в один кадр), текстура —
//! `materials/pfx/proj*.dds`, размер — `scaleproperty.DefaultScale` из
//! `data/objects/misc/pfx/proj*.prop` (стрела 0.16 → древко 0.54 тайла, ядро
//! 0.133 → шар 0.115 тайла).
//!
//! Примитивы подменяют отсутствующие модели. Носитель `point` не имеет меша
//! (`point.prop:13-16`), его отрисовка передана в `particles` (N-C72).
//!
//! Вспышка разрыва (`sync_bursts`) — по-прежнему наш гаснущий диск: у
//! оригинала это `customexplosions` и эффекты, не меши.

use crate::game::Game;
use crate::{GameDirRes, GameEnt};
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::image::{CompressedImageFormats, ImageSampler, ImageType};
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use client::logic::projectiles::{ProjObject, ProjShape, BURST_SECS};
use std::collections::{HashMap, HashSet};
use std::f32::consts::FRAC_PI_2;

/// Длина и толщина древка, тайлы.
const ARROW_LEN: f32 = 0.55;
const ARROW_THICK: f32 = 0.06;
/// Радиус ядра, тайлы.
const BALL_R: f32 = 0.08;
/// Высота диска-вспышки над землёй (борьба с z-fight, как у трупов).
const Y_FLASH: f32 = 0.03;
/// Ступени затухания вспышки (квантуем в материалы, чтобы не плодить ассеты).
const FLASH_BUCKETS: u8 = 6;
/// Диск разрыва подрастает от этой доли радиуса до полного.
const FLASH_GROW_FROM: f32 = 0.45;

/// Ключ кэша материалов снарядов.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum MatKey {
    Arrow,
    Ball,
    /// `arrow` — пыль от стрелы, иначе огонь ядра/картечи.
    Flash {
        arrow: bool,
        bucket: u8,
    },
}

#[derive(Clone, Copy)]
struct ProjEnt {
    ent: Entity,
    obj: ProjObject,
    /// Меш игры (иначе примитив-заглушка) — от этого зависит ось модели,
    /// вдоль которой снаряд смотрит вперёд.
    real: bool,
}

/// Готовые ассеты объекта-снаряда игры.
#[derive(Clone)]
struct ProjAssets {
    mesh: Handle<Mesh>,
    mat: Handle<StandardMaterial>,
}

/// Keep the same real mesh/material queued for several frames while the
/// renderer uploads assets and specializes the opaque pipeline.
const PRIME_FRAMES: u8 = 8;

struct PrimeProjectiles {
    entities: [Entity; 2],
    frames_left: u8,
}

#[derive(Resource, Default)]
pub struct ProjRes {
    pub(crate) particles: crate::particles::Scene,
    pub(crate) craters: crate::craters::Scene,
    /// Слот `World::projectiles` → сущность.
    ents: Vec<Option<ProjEnt>>,
    /// Ключ вспышки → (сущность, ступень затухания).
    flashes: HashMap<u64, (Entity, u8)>,
    /// Объект игры → ассеты; `None` — не загрузился, рисуем примитив
    /// (повторно не пробуем: иначе каждый кадр лез бы в файлы).
    models: HashMap<ProjObject, Option<ProjAssets>>,
    primed: bool,
    priming: Option<PrimeProjectiles>,
    arrow_mesh: Option<Handle<Mesh>>,
    ball_mesh: Option<Handle<Mesh>>,
    /// Круг радиуса 1 — размер вспышки задаётся масштабом трансформа.
    flash_mesh: Option<Handle<Mesh>>,
    mats: HashMap<MatKey, Handle<StandardMaterial>>,
}

fn material(
    res: &mut ProjRes,
    materials: &mut Assets<StandardMaterial>,
    key: MatKey,
) -> Handle<StandardMaterial> {
    if let Some(h) = res.mats.get(&key) {
        return h.clone();
    }
    let mat = match key {
        // Древко светлее травы: на зелёном фоне тёмная стрела теряется.
        MatKey::Arrow => StandardMaterial {
            base_color: Color::srgb(0.90, 0.78, 0.48),
            unlit: true,
            ..default()
        },
        MatKey::Ball => StandardMaterial {
            base_color: Color::srgb(0.10, 0.10, 0.11),
            unlit: true,
            ..default()
        },
        MatKey::Flash { arrow, bucket } => {
            let t = bucket as f32 / FLASH_BUCKETS as f32;
            // Пыль от стрелы намеренно СВЕТЛАЯ: бурый оттенок на траве
            // C3 (≈130,150,90) не читается вовсе — замер кадров стенда
            // (первый прогон, пыль 0.80/0.74/0.58 при α 0.55 давала на экране
            // 162,172,122 — глазом не отличить от травы).
            let (r, g, b) = if arrow {
                (0.95, 0.91, 0.78)
            } else {
                (1.00, 0.80 - 0.35 * t, 0.35 - 0.25 * t) // вспышка → уголёк
            };
            StandardMaterial {
                base_color: Color::srgba(r, g, b, (1.0 - t) * if arrow { 0.7 } else { 0.9 }),
                unlit: true,
                alpha_mode: AlphaMode::Blend,
                ..default()
            }
        }
    };
    let h = materials.add(mat);
    res.mats.insert(key, h.clone());
    h
}

/// Переключить видимость сущности (запись только на смене — иначе кадр
/// каждый раз трогал бы change detection).
fn set_shown(vis: &mut Query<&mut Visibility>, ent: Entity, shown: bool) {
    if let Ok(mut v) = vis.get_mut(ent) {
        let want = if shown {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *v != want {
            *v = want;
        }
    }
}

/// Меш снаряда. Оба вытянуты вдоль локальной +Y, поэтому наклон по скорости —
/// это `Quat::from_rotation_arc(Vec3::Y, dir)`.
fn shape_mesh(res: &mut ProjRes, meshes: &mut Assets<Mesh>, shape: ProjShape) -> Handle<Mesh> {
    match shape {
        ProjShape::Arrow => res
            .arrow_mesh
            .get_or_insert_with(|| meshes.add(Cuboid::new(ARROW_THICK, ARROW_LEN, ARROW_THICK)))
            .clone(),
        ProjShape::Ball => res
            .ball_mesh
            .get_or_insert_with(|| meshes.add(Sphere::new(BALL_R)))
            .clone(),
    }
}

/// Ассеты объекта-снаряда игры: разбор `.prop`/`.actor`/`.osm` один раз на
/// объект, дальше — из кэша. При отсутствии модели рисуем примитив.
fn proj_assets(
    res: &mut ProjRes,
    obj: ProjObject,
    game_dir: &GameDirRes,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
    materials: &mut Assets<StandardMaterial>,
) -> Option<ProjAssets> {
    if let Some(cached) = res.models.get(&obj) {
        return cached.clone();
    }
    let built = obj
        .has_mesh()
        .then_some(game_dir.0.as_deref())
        .flatten()
        .and_then(
            |dir| match client::logic::projectiles::load_proj_model(dir, obj) {
                Ok(m) => Some(m),
                Err(e) => {
                    warn!("снаряд {}: модель не загрузилась ({e:#})", obj.basename());
                    None
                }
            },
        )
        .map(|model| {
            let normals = importer::smooth_normals(&model.positions, &model.indices);
            let mut mesh = Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::RENDER_WORLD,
            );
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, model.positions.clone());
            mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, model.uvs.clone());
            mesh.insert_indices(Indices::U32(model.indices.clone()));
            let texture = model.texture.as_ref().and_then(|path| {
                let bytes = std::fs::read(path)
                    .map_err(|e| warn!("снаряд: текстура {} не читается: {e}", path.display()))
                    .ok()?;
                let image = Image::from_buffer(
                    &bytes,
                    ImageType::Extension("dds"),
                    CompressedImageFormats::all(),
                    true,
                    ImageSampler::Default,
                    RenderAssetUsages::RENDER_WORLD,
                )
                .map_err(|e| warn!("снаряд: текстура {} не декодируется: {e}", path.display()))
                .ok()?;
                Some(images.add(image))
            });
            ProjAssets {
                mesh: meshes.add(mesh),
                // Как у зданий: диффузка как есть, модели GSC — без отсечения
                // задних граней (оперение стрелы — двусторонние плоскости).
                mat: materials.add(StandardMaterial {
                    base_color: Color::WHITE,
                    base_color_texture: texture,
                    perceptual_roughness: 1.0,
                    metallic: 0.0,
                    double_sided: true,
                    cull_mode: None,
                    ..default()
                }),
            }
        });
    res.models.insert(obj, built.clone());
    built
}

fn projectile_assets(
    res: &mut ProjRes,
    obj: ProjObject,
    shape: ProjShape,
    game_dir: &GameDirRes,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
    materials: &mut Assets<StandardMaterial>,
) -> (ProjAssets, bool) {
    if let Some(assets) = proj_assets(res, obj, game_dir, meshes, images, materials) {
        return (assets, true);
    }
    let mesh = shape_mesh(res, meshes, shape);
    let key = match shape {
        ProjShape::Arrow => MatKey::Arrow,
        ProjShape::Ball => MatKey::Ball,
    };
    (
        ProjAssets {
            mesh,
            mat: material(res, materials, key),
        },
        false,
    )
}

/// The opaque projectile pipeline needs the same material specialization as
/// a live shot. Queue the meshes behind the camera, where rasterization
/// cannot contribute pixels, with CPU frustum culling disabled.
#[allow(clippy::too_many_arguments)]
fn prime_projectiles(
    res: &mut ProjRes,
    commands: &mut Commands,
    camera: &Query<&Transform, With<Camera3d>>,
    tfs: &mut Query<&mut Transform, Without<Camera3d>>,
    game_dir: &GameDirRes,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
    materials: &mut Assets<StandardMaterial>,
) {
    if res.primed {
        return;
    }
    let Ok(cam) = camera.single() else {
        if let Some(warm) = res.priming.take() {
            for entity in warm.entities {
                commands.entity(entity).despawn();
            }
        }
        return;
    };
    let behind = cam.translation - *cam.forward() * 2.0;
    if let Some(mut warm) = res.priming.take() {
        if warm.frames_left > 0 {
            warm.frames_left -= 1;
            for entity in warm.entities {
                if let Ok(mut tf) = tfs.get_mut(entity) {
                    tf.translation = behind;
                }
            }
            res.priming = Some(warm);
        } else {
            for entity in warm.entities {
                commands.entity(entity).despawn();
            }
            res.primed = true;
        }
        return;
    }

    let entities = [ProjObject::Arrow, ProjObject::CannonBall].map(|obj| {
        let (assets, _) = projectile_assets(
            res,
            obj,
            obj.fallback(),
            game_dir,
            meshes,
            images,
            materials,
        );
        commands
            .spawn((
                GameEnt,
                Mesh3d(assets.mesh),
                MeshMaterial3d(assets.mat),
                Transform::from_translation(behind),
                Visibility::Inherited,
                NoFrustumCulling,
                NotShadowCaster,
            ))
            .id()
    });
    res.priming = Some(PrimeProjectiles {
        entities,
        frames_left: PRIME_FRAMES - 1,
    });
}

/// Разворот снаряда. `tangent` — это `RotateToTangent` оригинала
/// ([`client::logic::projectiles::rotate_to_tangent`]): свойство ставится
/// только внутри ветки `fly` (`weapon.script:951-952`) и только при `brotate`,
/// то есть носом вперёд летит одна стрела. Ядро и граната (`angle`) доворота
/// не имеют вовсе. У стрелы `RotateToTangent` (+0x5a, запись в 0x62338f)
/// заменяет вращение со скоростью `RotationSpeed` (+0x44, 0x620830):
/// 0x624ad2 прыгает в 0x624b5a мимо 0x624af8. Обломки здания вращает
/// [`crate::worldfx::advance_debris`].
///
/// Ось «вперёд» у меша игры — −Z (общая конвенция клиента после
/// `vat::to_bevy`: остриё стрелы лежит в −Y модели), у примитива-бруска — +Y.
fn proj_rotation(tangent: bool, real: bool, dir: Vec3) -> Quat {
    if !tangent {
        return Quat::IDENTITY;
    }
    let from = if real { Vec3::NEG_Z } else { Vec3::Y };
    Quat::from_rotation_arc(from, dir)
}

fn flash_mesh(res: &mut ProjRes, meshes: &mut Assets<Mesh>) -> Handle<Mesh> {
    res.flash_mesh
        .get_or_insert_with(|| meshes.add(Circle::new(1.0)))
        .clone()
}

/// Снаряды в полёте: позиция и наклон — из [`client::logic::projectiles`].
#[allow(clippy::too_many_arguments)] // рендер-системе нужны все эти ресурсы
pub fn sync_projectiles(
    mut commands: Commands,
    game: Res<Game>,
    fow: Res<crate::fow::FowRes>,
    game_dir: Res<GameDirRes>,
    mut res_proj: ResMut<ProjRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut tfs: Query<&mut Transform, Without<Camera3d>>,
    mut vis: Query<&mut Visibility>,
    camera: Query<&Transform, With<Camera3d>>,
) {
    let res = &mut *res_proj;
    prime_projectiles(
        res,
        &mut commands,
        &camera,
        &mut tfs,
        &game_dir,
        &mut meshes,
        &mut images,
        &mut materials,
    );
    let n = game.projs.curr.len();
    if res.ents.len() < n {
        res.ents.resize_with(n, || None);
    }
    for i in 0..res.ents.len() {
        let sample = if i < n {
            game.projs.sample(i, game.alpha)
        } else {
            None
        };
        let Some(s) = sample.filter(|s| s.obj.has_mesh()) else {
            if let Some(e) = res.ents[i].take() {
                commands.entity(e.ent).despawn();
            }
            continue;
        };
        let pos = Vec3::from_array(s.pos);
        let dir = Vec3::from_array(s.dir);
        // Стрела в тумане не видна: стреляют по нам из темноты, как в
        // оригинале (сам ВЫСТРЕЛ туман не отменяет — он на симуляцию не
        // влияет, `unit.script:5519`).
        let shown = fow.shows_world(pos.x, pos.z) && fow.shows_world(s.base_pos[0], s.base_pos[2]);
        match res.ents[i] {
            // Слот переиспользован снарядом ДРУГОГО вида — пересобрать.
            Some(e) if e.obj != s.obj => {
                commands.entity(e.ent).despawn();
                res.ents[i] = None;
            }
            Some(e) => {
                if let Ok(mut tf) = tfs.get_mut(e.ent) {
                    tf.translation = pos;
                    tf.rotation = proj_rotation(s.tangent, e.real, dir);
                }
                set_shown(&mut vis, e.ent, shown);
                continue;
            }
            None => {}
        }
        let (assets, real) = projectile_assets(
            res,
            s.obj,
            s.shape,
            &game_dir,
            &mut meshes,
            &mut images,
            &mut materials,
        );
        let rot = proj_rotation(s.tangent, real, dir);
        let ent = commands
            .spawn((
                GameEnt,
                Mesh3d(assets.mesh),
                MeshMaterial3d(assets.mat),
                Transform::from_translation(pos).with_rotation(rot),
                if shown {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                },
            ))
            .id();
        res.ents[i] = Some(ProjEnt {
            ent,
            obj: s.obj,
            real,
        });
    }
}

/// Вспышки разрыва: диск радиусом урона по площади в точке `burst`, подрастает
/// и гаснет за [`BURST_SECS`]. Ради читаемости AoE — именно радиус ядра, а не
/// «красивый» размер: диск показывает, кого этот разрыв мог задеть.
///
/// Диск лежит НА ЗЕМЛЕ под точкой разрыва, даже когда снаряд разорвался в
/// воздухе (картечь башни рвётся в двух метрах над землёй у ствола). Это
/// осознанно: урон по площади в симе двумерный — `sim::projectile` берёт круг
/// радиусом `gWeapons[id].radius` в плоскости карты, и диск на земле показывает
/// ровно накрытую площадь, а не высоту вспышки.
#[allow(clippy::too_many_arguments)] // рендер-системе нужны все эти ресурсы
pub fn sync_bursts(
    mut commands: Commands,
    game: Res<Game>,
    relief: Res<crate::scene::ReliefRes>,
    fow: Res<crate::fow::FowRes>,
    mut res_proj: ResMut<ProjRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut tfs: Query<&mut Transform>,
    mut mats: Query<&mut MeshMaterial3d<StandardMaterial>>,
    mut vis: Query<&mut Visibility>,
) {
    let res = &mut *res_proj;
    let flat = Quat::from_rotation_x(-FRAC_PI_2);
    let mut live: HashSet<u64> = HashSet::with_capacity(game.projs.bursts.len());
    for b in &game.projs.bursts {
        if b.child_impact_fx || b.arrow {
            continue;
        }
        live.insert(b.key);
        let shown = fow.shows_world(b.x, b.y);
        let t = (b.age / BURST_SECS).clamp(0.0, 1.0);
        let r = b.radius * (FLASH_GROW_FROM + (1.0 - FLASH_GROW_FROM) * t);
        let bucket = (t * FLASH_BUCKETS as f32)
            .floor()
            .clamp(0.0, (FLASH_BUCKETS - 1) as f32) as u8;
        match res.flashes.get(&b.key).copied() {
            Some((ent, had)) => {
                if let Ok(mut tf) = tfs.get_mut(ent) {
                    tf.scale = Vec3::splat(r);
                }
                set_shown(&mut vis, ent, shown);
                if had != bucket {
                    let key = MatKey::Flash {
                        arrow: b.arrow,
                        bucket,
                    };
                    let h = material(res, &mut materials, key);
                    if let Ok(mut m) = mats.get_mut(ent) {
                        m.0 = h;
                    }
                    res.flashes.insert(b.key, (ent, bucket));
                }
            }
            None => {
                let mesh = flash_mesh(res, &mut meshes);
                let mat = material(
                    res,
                    &mut materials,
                    MatKey::Flash {
                        arrow: b.arrow,
                        bucket,
                    },
                );
                let ent = commands
                    .spawn((
                        GameEnt,
                        Mesh3d(mesh),
                        MeshMaterial3d(mat),
                        // Плоский диск на земле: тень от него не нужна.
                        NotShadowCaster,
                        Transform::from_translation(world_position(&relief, [b.x, Y_FLASH, b.y]))
                            .with_rotation(flat)
                            .with_scale(Vec3::splat(r)),
                        if shown {
                            Visibility::Inherited
                        } else {
                            Visibility::Hidden
                        },
                    ))
                    .id();
                res.flashes.insert(b.key, (ent, bucket));
            }
        }
    }
    res.flashes.retain(|k, (ent, _)| {
        let keep = live.contains(k);
        if !keep {
            commands.entity(*ent).despawn();
        }
        keep
    });
}

/// Высоту над землёй переводим в мир уже после интерполяции XZ.
/// Между двумя тиками снаряд может пересечь гребень.
fn world_position(relief: &crate::scene::ReliefRes, [x, h, z]: [f32; 3]) -> Vec3 {
    Vec3::new(x, relief.y(x, z) + h, z)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::water::HeightField;
    use crate::scene::ReliefRes;
    use client::logic::projectiles::{view, ProjInterp};
    use sim::weapon::{W_NUCL2P, W_NUCL3M, W_NUCL3MONONEW};
    use sim::{Fx, Map, Projectile, World, V2};
    use std::sync::Arc;

    #[test]
    fn projectile_priming_reuses_assets_and_cleans_up_behind_camera() {
        let mut app = App::new();
        app.insert_resource(Game::new())
            .insert_resource(GameDirRes(None))
            .init_resource::<crate::scene::ReliefRes>()
            .init_resource::<crate::fow::FowRes>()
            .init_resource::<ProjRes>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_systems(Update, sync_projectiles);
        let cam = Transform::from_xyz(4., 10., 4.).looking_at(Vec3::ZERO, Vec3::Y);
        app.world_mut().spawn((Camera3d::default(), cam));
        app.update();
        let res = app.world().resource::<ProjRes>();
        let warm = res.priming.as_ref().unwrap().entities;
        assert!(res.ents.is_empty());
        for (entity, obj) in warm
            .into_iter()
            .zip([ProjObject::Arrow, ProjObject::CannonBall])
        {
            let world = app.world();
            let tf = world.get::<Transform>(entity).unwrap();
            assert!((tf.translation - cam.translation).dot(*cam.forward()) < 0.0);
            assert!(world.get::<NoFrustumCulling>(entity).is_some());
            assert!(world.get::<NotShadowCaster>(entity).is_some());
            let (expected_mesh, expected_mat) = match obj {
                ProjObject::Arrow => (res.arrow_mesh.as_ref().unwrap(), &res.mats[&MatKey::Arrow]),
                _ => (res.ball_mesh.as_ref().unwrap(), &res.mats[&MatKey::Ball]),
            };
            assert_eq!(&world.get::<Mesh3d>(entity).unwrap().0, expected_mesh);
            assert_eq!(
                &world
                    .get::<MeshMaterial3d<StandardMaterial>>(entity)
                    .unwrap()
                    .0,
                expected_mat
            );
        }
        for _ in 1..PRIME_FRAMES {
            app.update();
            assert!(warm
                .iter()
                .all(|&entity| app.world().get_entity(entity).is_ok()));
        }
        app.update();
        assert!(warm
            .iter()
            .all(|&entity| app.world().get_entity(entity).is_err()));
        assert!(app.world().resource::<ProjRes>().primed);
        assert!(app.world().resource::<ProjRes>().priming.is_none());
        app.update();
        assert!(app.world().resource::<ProjRes>().priming.is_none());
    }

    #[test]
    fn first_cannonball_spawns_visible_with_project_owned_fallback() {
        use client::logic::projectiles::ProjectileView;
        let mut game = Game::new();
        game.projs.push(
            vec![ProjectileView {
                generation: 1,
                alive: true,
                trail: None,
                obj: ProjObject::CannonBall,
                shape: ProjShape::Ball,
                tangent: false,
                start: [2.0, 3.0],
                tower_start_y: None,
                burst: [8.0, 3.0],
                progress: 0.1,
                height: 0.4,
                slope: 0.0,
                blast: 0.0,
                child_impact_fx: false,
                release: None,
            }],
            &[],
        );
        let mut app = App::new();
        app.insert_resource(game)
            .insert_resource(GameDirRes(None))
            .init_resource::<crate::scene::ReliefRes>()
            .init_resource::<crate::fow::FowRes>()
            .init_resource::<ProjRes>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_systems(Update, sync_projectiles);
        app.update();
        let entity = app.world().resource::<ProjRes>().ents[0].unwrap().ent;
        assert_eq!(
            *app.world().get::<Visibility>(entity).unwrap(),
            Visibility::Inherited
        );
        let transform = app.world().get::<Transform>(entity).unwrap();
        assert!(transform
            .translation
            .abs_diff_eq(Vec3::new(2.6, 0.4, 3.0), 1e-6));
        assert!(app.world().get::<Mesh3d>(entity).is_some());
        app.update();
        assert_eq!(
            app.world().resource::<ProjRes>().ents[0].unwrap().ent,
            entity
        );
    }

    #[test]
    fn arrow_tangent_replaces_spin() {
        use client::logic::projectiles::rotate_to_tangent;
        for sid in ["STRELA", "OSTRELA"] {
            let tangent = rotate_to_tangent(sid, sim::Propagation::Fly);
            let dir = Vec3::new(0.0, 1.0, -1.0).normalize();
            let rotation = proj_rotation(tangent, true, dir);
            assert!((rotation * Vec3::NEG_Z).abs_diff_eq(dir, 1e-6));
            assert!((rotation * Vec3::X).abs_diff_eq(Vec3::X, 1e-6));
        }
        assert_eq!(proj_rotation(false, true, Vec3::Y), Quat::IDENTITY);
    }

    /// Геометрия теста flat_ball_hits_the_wall_on_its_path_and_the_steep_bomb_flies_over
    /// из sim/src/projectile.rs. Под стеной гребень, концы пути на нулевой отметке.
    #[test]
    fn projectile_crosses_raised_wall_at_simulated_height() {
        let mut w = World::new(1, Map::open(32, 32), Vec::new());
        w.map.set_height(11, 20, Fx::from_num(2));
        w.map.set_height(12, 20, Fx::from_num(4));
        let relief = ReliefRes(Some(Arc::new(HeightField::from_map(&w.map))));
        let edge = V2::new(Fx::from_num(23) / 2, Fx::from_num(20));
        let ground = w.map.height_at(edge).to_num::<f32>();
        assert_eq!(ground, 3.0);
        let top = ground + 1.05;
        for weapon in [W_NUCL2P, W_NUCL3M, W_NUCL3MONONEW] {
            let wt = &w.weapons[weapon as usize];
            let dist = Fx::from_num(25);
            let total = wt.flight_ticks(dist);
            let tick = total * 26 / 100;
            let alpha = (total * 26 % 100) as f32 / 100.0;
            w.projectiles = vec![Projectile {
                generation: 0,
                alive: true,
                weapon,
                owner: None,
                owner_player: 0,
                owner_damage: 0,
                kind: sim::class::KIND_CANNONBALL,
                target: None,
                start: V2::from_int(5, 20),
                dest: V2::from_int(30, 20),
                start_y: sim::Fx::ZERO,
                dest_y: sim::Fx::ZERO,
                fuse: total - tick,
            }];
            let mut interp = ProjInterp::new();
            interp.resync(view(&w));
            w.projectiles[0].fuse -= 1;
            interp.push(view(&w), &[]);
            let pos = Vec3::from_array(interp.sample(0, alpha).unwrap().pos);
            let p = &w.projectiles[0];
            let height = |t| {
                p.height_at(&w.weapons, Fx::from_num(t) / Fx::from_num(total))
                    .to_num::<f32>()
            };
            let a = height(tick);
            let b = height(tick + 1);
            assert!((pos.x - 11.5).abs() < 1e-5 && pos.z == 20.0);
            assert!((pos.y - a - (b - a) * alpha).abs() < 1e-5, "{pos:?}");
            assert_eq!(pos.y < top, weapon == W_NUCL2P, "{pos:?}");
        }
        assert_eq!(
            world_position(&relief, [11.5, Y_FLASH, 20.0]).y,
            ground + Y_FLASH
        );
    }
}
