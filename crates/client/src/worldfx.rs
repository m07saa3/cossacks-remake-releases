//! Эффекты мира вокруг здания: взрыв обломков при смерти и дым повреждения
//! (`docs/spec/world-effects.md` §3.3-3.4).
//!
//! Решения — «взрывать ли», «где родятся обломки», «сколько точек горит» —
//! живут в [`client::logic::worldfx`] и покрыты тестами без окна; здесь только
//! сущности Bevy и их движение.
//!
//! # Почему примитивы, а не спрайты
//!
//! У оригинала это спрайтовые эффекты `data/pfx`: обломок — летящий меш
//! `debris_stone` со шлейфом `fragtrail`, взрыв — `grenadeexp`, вспышка —
//! `expflash` (`distexpflare` + `distexpring`), дым — четвёрка зацикленных
//! спрайтов `buildingfire*`/`buildingsmoke*` (§4.3). Процедурные шлейфы
//! обломков и оба слоя `expflash` рисует [`crate::particles`].
//! Очаги используют собственные процедурные текстуры с отдельными часами
//! для каждой точки. Обломки и вспышки рисуются кубиком и гаснущим диском.
//!
//! # Чего здесь нет
//!
//! Урона от обломков (в оригинале `debrisstone` бьёт на 300, `weapon.script:381`)
//! — снаряды рождает ядро, клиент в симуляцию не пишет. Это долг ядра.

use crate::fow::FowRes;
use crate::game::{Game, NetRes};
use crate::scene::ReliefRes;
use crate::GameEnt;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use client::logic::worldfx::{self, DebrisKind, FxRng, SmokePoint};
use sim::building;
use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::sync::Arc;
use std::time::Duration;

mod fire;

/// Размер каменного обломка, тайлы (читаемость на типовом зуме — как у ядра в
/// [`crate::projectiles`], настоящий `debris_stone.osm` мы ещё не грузим).
const CHUNK_SIZE: f32 = 0.12;

/// Начальная скорость обломка, тайлы/с: `_misc_PixelsToTiles(15)` = 0.28 тайла
/// за движковый шаг (`weapon.script:381`, `gc_tiles_to_pixels = 0.01875`),
/// принятый за тик 1/20 с. Размерность движковой `speed` из данных не выводится
/// (§6.3 спеки), поэтому число здесь — допущение, а не цитата.
const CHUNK_SPEED: f32 = 5.6;

/// Гравитация обломка, тайлы/с²: `gc_weapon_gravity_3` (`weapon.script:381`)
/// — тоже движковая единица; взята так, чтобы обломок летел около секунды.
const CHUNK_GRAVITY: f32 = 12.0;

/// Разлёт обломка от вертикали, радианы (конус `propagation = random1`).
const CHUNK_CONE: f32 = 0.9;

/// Взрыв обломка `PUEXPBUILDINGDEATH` — `grenadeexp`, 128 кадров при 71.43 fps.
const GRENADE_SECS: f32 = 1.792;
/// Пыль `SMALL2` под упавшим обломком (`weapon.script:566`) — `impactdust`:
/// 128 кадров при 71.4286 fps (`source.pfx:1277`, `:1283`), как у гранаты.
const DUST_SECS: f32 = 1.792;

/// РАДИУСЫ вспышек, тайлы — половина габарита спрайта (§4.3 даёт размер
/// ПОПЕРЁК: `grenadeexp` 128/50 = 2.56,
/// `impactdust` 128/100 = 1.28). Клиентская конвенция «диск задаётся радиусом»
/// — та же, что у разрывов снарядов (`projectiles.rs`).
const GRENADE_R: f32 = 1.28;
const DUST_R: f32 = 0.64;

/// Ступеней затухания (квантуем альфу в материалы — как у вспышек снарядов).
const BUCKETS: u8 = 6;

/// Высота диска над землёй (борьба с z-fight).
const Y_DISC: f32 = 0.04;

/// Ключ кэша материалов.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum MatKey {
    Stone,
    Fire(u8),
    /// Гаснущий диск: вид и ступень.
    Grenade(u8),
    /// Клуб дыма по ступени.
    Smoke(u8),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum FlashKind {
    /// `grenadeexp` от `PUEXPBUILDINGDEATH`.
    Grenade,
    /// `impactdust` под упавшим обломком.
    Dust,
}

/// Летящий каменный обломок.
struct Chunk {
    ent: Entity,
    pos: Vec3,
    vel: Vec3,
    spin: Vec3,
}

/// Угловая скорость обломка, рад/с. `weapon.script:932–939` (random1).
/// В движке ось — направление × Y (0x624ae1–0x624af3, 0x4a2a60).
/// Матрица 0x4a3f34, применённая в 0x4a4910, крутит X к −Y для оси Z,
/// поэтому для Bevy меняем порядок множителей. При строго вертикальном
/// вылете поперечная ось не определена, оставляем обломок без вращения.
fn debris_spin(velocity: Vec3, random: f32) -> Vec3 {
    Vec3::Y.cross(velocity).normalize_or_zero() * (2.0 + random * 8.0)
}

// 0x624af8–0x624b1c: RotationSpeed × шаг времени, угол передаётся
// в fsincos без пересчёта (0x4a3f44–0x4a3f4d, 0x4a663a).
fn rotate_debris(tf: &mut Transform, spin: Vec3, dt: f32) {
    tf.rotate(Quat::from_scaled_axis(spin * dt));
}

/// Гаснущий диск.
struct Flash {
    ent: Entity,
    kind: FlashKind,
    position: Vec3,
    /// Возраст, секунды, и полный срок.
    age: f32,
    life: f32,
    radius: f32,
    bucket: u8,
}

/// Одна горящая точка здания: язычок огня у самой точки и клуб дыма над ней.
struct Puff {
    fire: Entity,
    smoke: Entity,
    born: Duration,
    mirror: bool,
    frame: u8,
}

/// Дым одного здания.
struct SmokeSlot {
    generation: u32,
    /// `TObj.smokecount` — сколько точек уже горит.
    lit: i32,
    /// Тик мира, на котором в последний раз двигали счётчик
    /// (`progresstick mod cProgressSmokeIncrease`).
    last_tick: u64,
    /// Тик мира, на котором счётчик уже пересчитывали в этом матче: шаг идёт
    /// раз в ТИК, а не в кадр (у оригинала — раз в прогресс-тик объекта).
    stepped_tick: u64,
    puffs: Vec<Puff>,
    rng: FxRng,
}

/// Сущности эффектов мира: обломки, вспышки, дым.
#[derive(Resource, Default)]
pub struct WorldFxRes {
    chunks: Vec<Chunk>,
    flashes: Vec<Flash>,
    /// Слот `World::buildings` → дым этого здания.
    smoke: Vec<Option<SmokeSlot>>,
    /// Класс здания → точки `SmokePoints` из `objcustom.cfg` (лениво, один раз).
    points: HashMap<u16, Arc<[SmokePoint]>>,
    /// Текст `objcustom.cfg` целиком: читается один раз на матч, из него режутся
    /// точки классов (пустая строка — копии игры нет, дыма не будет).
    objcustom: Option<String>,
    /// Класс здания → `aabbheight` его `.prop` (лениво, один раз на класс).
    heights: HashMap<u16, f32>,
    chunk_mesh: Option<Handle<Mesh>>,
    disc_mesh: Option<Handle<Mesh>>,
    puff_mesh: Option<Handle<Mesh>>,
    puff_images: Option<[Handle<Image>; 2]>,
    mats: HashMap<MatKey, Handle<StandardMaterial>>,
}

impl WorldFxRes {
    #[cfg(test)]
    pub(crate) fn fire_count(&self) -> usize {
        self.smoke
            .iter()
            .flatten()
            .map(|slot| slot.puffs.len())
            .sum()
    }

    pub(crate) fn chunk_positions(&self) -> impl Iterator<Item = (Entity, Vec3)> + '_ {
        self.chunks.iter().map(|c| (c.ent, c.pos))
    }

    pub(crate) fn dust_positions(&self) -> impl Iterator<Item = (Entity, Vec3, f32)> + '_ {
        self.flashes
            .iter()
            .filter_map(|f| (f.kind == FlashKind::Dust).then_some((f.ent, f.position, f.age)))
    }

    /// `aabbheight` класса зданий, тайлы — авторский `CustomBoundingAABB` из
    /// `.prop` (`unit.script:11436-11438`, [`worldfx::aabb_height`]). Тот же
    /// источник, что у полоски здоровья ([`crate::worldhud`]): значения уже в
    /// тайлах и на `DefaultScale` не множатся. Без копии игры — куб ±0.5
    /// шаблона (`importer::PropShape::default`), то есть 0.5 тайла.
    pub fn aabb_height(&mut self, class: u16, sid: &str, dir: &crate::GameDirRes) -> f32 {
        if let Some(h) = self.heights.get(&class) {
            return *h;
        }
        let shape = dir
            .0
            .as_ref()
            .and_then(|d| importer::load_shape(d, importer::RACE_BUILDINGS, sid).ok())
            .unwrap_or_default();
        let h = worldfx::aabb_height(shape.aabb_min[1], shape.aabb_max[1]);
        self.heights.insert(class, h);
        h
    }
}

fn material(
    res: &mut WorldFxRes,
    materials: &mut Assets<StandardMaterial>,
    key: MatKey,
) -> Handle<StandardMaterial> {
    if let Some(h) = res.mats.get(&key) {
        return h.clone();
    }
    let mat = match key {
        // Камень руин: тот же серо-бежевый ряд, что у `debris.dds`.
        MatKey::Stone => StandardMaterial {
            base_color: Color::srgb(0.55, 0.51, 0.45),
            perceptual_roughness: 1.0,
            ..default()
        },
        MatKey::Fire(bucket) => StandardMaterial {
            base_color: Color::linear_rgba(
                2.8,
                0.95,
                0.15,
                0.5 + 0.2 * bucket as f32 / BUCKETS as f32,
            ),
            base_color_texture: res.puff_images.as_ref().map(|images| images[0].clone()),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            cull_mode: None,
            ..default()
        },
        MatKey::Grenade(bucket) => {
            let t = bucket as f32 / BUCKETS as f32;
            StandardMaterial {
                base_color: Color::srgba(1.0, 0.72 - 0.35 * t, 0.30 - 0.22 * t, 0.85 * (1.0 - t)),
                unlit: true,
                alpha_mode: AlphaMode::Blend,
                ..default()
            }
        }
        MatKey::Smoke(bucket) => {
            let t = bucket as f32 / BUCKETS as f32;
            let shade = 0.1568627 * (1. - t) / (1. + 2. * t) + 0.0392156 * t;
            let alpha = if t < 0.5 {
                0.75 + 0.3 * t
            } else {
                0.9 - 0.8 * (t - 0.5)
            };
            StandardMaterial {
                base_color: Color::srgba(shade, shade, shade, alpha),
                base_color_texture: res.puff_images.as_ref().map(|images| images[1].clone()),
                unlit: true,
                alpha_mode: AlphaMode::Blend,
                cull_mode: None,
                ..default()
            }
        }
    };
    let h = materials.add(mat);
    res.mats.insert(key, h.clone());
    h
}

fn bucket_of(t: f32) -> u8 {
    (t * BUCKETS as f32)
        .floor()
        .clamp(0.0, (BUCKETS - 1) as f32) as u8
}

/// Всё, что взрыву нужно знать о погибшем здании. Собирает [`crate::buildings`]
/// в кадре смерти слота — там ещё живы и класс, и меш корпуса.
pub struct DeathCtx<'a> {
    pub relief: &'a ReliefRes,
    pub started: std::time::Duration,
    /// Центр якорной полуклетки, тайлы сима.
    pub pos: (f32, f32),
    /// Занятые полуклетки маски (`Footprint::cells`).
    pub cells: &'a [(i16, i16)],
    /// Высота AABB корпуса, тайлы (`unit.script:11436-11438`).
    pub aabb_h: f32,
    pub map_w: f32,
    pub map_h: f32,
    /// Сид «случайности» взрыва — `BuildingId` погибшего.
    pub seed: u64,
}

/// Взрыв при разрушении здания (§3.3): обломки из каждой занятой полуклетки
/// маски плюс `expflash` в центре. Гейты («достаточно ли достроено», «не
/// частокол ли», «не кадр ли достройки ворот») стоят у вызывающего —
/// [`client::logic::worldfx::explodes`].
pub fn spawn_building_death(
    commands: &mut Commands,
    res: &mut WorldFxRes,
    ctx: DeathCtx,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    let mut rng = FxRng::new(ctx.seed);
    let spawns = worldfx::debris_spawns(
        ctx.cells, ctx.pos.0, ctx.pos.1, ctx.aabb_h, ctx.map_w, ctx.map_h, &mut rng,
    );
    let chunk_mesh = res
        .chunk_mesh
        .get_or_insert_with(|| meshes.add(Cuboid::new(CHUNK_SIZE, CHUNK_SIZE, CHUNK_SIZE)))
        .clone();
    let stone = material(res, materials, MatKey::Stone);
    let ground = ctx.relief.y(ctx.pos.0, ctx.pos.1);
    for d in spawns {
        match d.kind {
            DebrisKind::Blast => {
                spawn_flash(
                    commands,
                    res,
                    materials,
                    meshes,
                    FlashKind::Grenade,
                    disc_anchor(ctx.relief, d.x, d.y, GRENADE_R),
                    GRENADE_R,
                    GRENADE_SECS,
                    Visibility::Hidden,
                );
            }
            DebrisKind::Stone => {
                // `propagation = random1` — разлёт в конусе вверх.
                let az = rng.next_f32() * TAU;
                let tilt = rng.next_f32() * CHUNK_CONE;
                let (st, ct) = tilt.sin_cos();
                let vel = Vec3::new(az.cos() * st, ct, az.sin() * st) * CHUNK_SPEED;
                let pos = Vec3::new(d.x, ground + d.height, d.y);
                let ent = commands
                    .spawn((
                        GameEnt,
                        Mesh3d(chunk_mesh.clone()),
                        MeshMaterial3d(stone.clone()),
                        Transform::from_translation(pos),
                        Visibility::Hidden,
                    ))
                    .id();
                let spin = debris_spin(vel, rng.next_f32());
                // Сохраняем траектории следующих обломков при том же seed:
                // раньше на случайную ось уходило ещё три числа.
                for _ in 0..3 {
                    rng.next_f32();
                }
                res.chunks.push(Chunk {
                    ent,
                    pos,
                    vel,
                    spin,
                });
            }
        }
    }
    // `gEffectLibrary.GetOrCreate('expflash', hnd)` (`unit.script:11509`) —
    // одна пара слоёв на здание независимо от числа клеток маски.
    commands.spawn((
        GameEnt,
        crate::particles::DeathFlash::new(ctx.pos, ctx.started),
    ));
}

/// Наклон диска по двум хордам уменьшает срез на склоне. Опору берём
/// в центре, на изломах рельефа плоский примитив остаётся приближением.
fn disc_anchor(relief: &ReliefRes, x: f32, z: f32, r: f32) -> Transform {
    let normal = Vec3::new(
        relief.y(x - r, z) - relief.y(x + r, z),
        2. * r,
        relief.y(x, z - r) - relief.y(x, z + r),
    )
    .normalize();
    Transform::from_xyz(x, relief.y(x, z) + Y_DISC, z)
        .with_rotation(Quat::from_rotation_arc(Vec3::Y, normal) * Quat::from_rotation_x(-FRAC_PI_2))
}

#[allow(clippy::too_many_arguments)] // все аргументы — ассеты Bevy
fn spawn_flash(
    commands: &mut Commands,
    res: &mut WorldFxRes,
    materials: &mut Assets<StandardMaterial>,
    meshes: &mut Assets<Mesh>,
    kind: FlashKind,
    at: Transform,
    radius: f32,
    life: f32,
    visibility: Visibility,
) {
    let mut entity = commands.spawn((
        GameEnt,
        NotShadowCaster,
        at.with_scale(Vec3::splat(radius * 0.45)),
        visibility,
    ));
    // SMALL2 is an airborne impactdust sprite. Its textured billboard is
    // batched by particles::sync, so it must not have a flat ground mesh.
    if kind == FlashKind::Grenade {
        let mesh = res
            .disc_mesh
            .get_or_insert_with(|| meshes.add(Circle::new(1.0)))
            .clone();
        let mat = material(res, materials, MatKey::Grenade(0));
        entity.insert((Mesh3d(mesh), MeshMaterial3d(mat)));
    }
    let ent = entity.id();
    res.flashes.push(Flash {
        ent,
        kind,
        position: at.translation,
        age: 0.0,
        life,
        radius,
        bucket: 0,
    });
}

fn effect_visibility(fow: &FowRes, x: f32, z: f32) -> Visibility {
    if fow.shows_world(x, z) {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    }
}

/// Полёт обломков и затухание вспышек. Обломок падает баллистически, а на земле
/// оставляет пыль `SMALL2` (`weapon.script:566` — единственный ребёнок обломка).
#[allow(clippy::too_many_arguments)]
pub fn advance_debris(
    mut commands: Commands,
    time: Res<Time>,
    net: Option<Res<NetRes>>,
    host: Option<Res<crate::hostctl::HostGuard>>,
    relief: Res<ReliefRes>,
    fow: Res<FowRes>,
    mut res_fx: ResMut<WorldFxRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut tfs: Query<(&mut Transform, &mut Visibility)>,
    mut mats: Query<&mut MeshMaterial3d<StandardMaterial>>,
) {
    let res = &mut *res_fx;
    let dt = crate::game::world_delta(time.delta(), net.as_deref(), host.as_deref()).as_secs_f32();
    let mut landed: Vec<(f32, f32)> = Vec::new();
    let mut i = 0;
    while i < res.chunks.len() {
        let c = &mut res.chunks[i];
        c.vel.y -= CHUNK_GRAVITY * dt;
        c.pos += c.vel * dt;
        if dt > 0.0 && c.pos.y <= relief.y(c.pos.x, c.pos.z) {
            landed.push((c.pos.x, c.pos.z));
            commands.entity(c.ent).despawn();
            res.chunks.swap_remove(i);
            continue;
        }
        // Система выполняется после sync_buildings и применённых Commands.
        // Обломок может за один кадр вылететь за пределы обзора здания.
        if let Ok((mut tf, mut vis)) = tfs.get_mut(c.ent) {
            vis.set_if_neq(effect_visibility(&fow, c.pos.x, c.pos.z));
            tf.translation = c.pos;
            rotate_debris(&mut tf, c.spin, dt);
        }
        i += 1;
    }
    for at in landed {
        spawn_flash(
            &mut commands,
            res,
            &mut materials,
            &mut meshes,
            FlashKind::Dust,
            disc_anchor(&relief, at.0, at.1, DUST_R),
            DUST_R,
            DUST_SECS,
            effect_visibility(&fow, at.0, at.1),
        );
    }

    let mut i = 0;
    while i < res.flashes.len() {
        let (ent, kind, age, life, radius, had) = {
            let f = &mut res.flashes[i];
            f.age += dt;
            (f.ent, f.kind, f.age, f.life, f.radius, f.bucket)
        };
        if age >= life {
            commands.entity(ent).despawn();
            res.flashes.swap_remove(i);
            continue;
        }
        let t = (age / life).clamp(0.0, 1.0);
        // Диск подрастает от половины радиуса к полному, как вспышка разрыва.
        if let Ok((mut tf, mut vis)) = tfs.get_mut(ent) {
            vis.set_if_neq(effect_visibility(&fow, tf.translation.x, tf.translation.z));
            tf.scale = Vec3::splat(radius * (0.45 + 0.55 * t));
        }
        let bucket = bucket_of(t);
        if kind == FlashKind::Grenade && bucket != had {
            res.flashes[i].bucket = bucket;
            let h = material(res, &mut materials, MatKey::Grenade(bucket));
            if let Ok(mut m) = mats.get_mut(ent) {
                m.0 = h;
            }
        }
        i += 1;
    }
}

/// Дым и огонь повреждённого ГОТОВОГО здания (§3.4).
///
/// Ветка оригинала живёт в `building.inc/nothing.inc:21-119` под
/// `arg_obj.bbuilt`: у недостроя дыма нет вовсе. Число горящих точек считает
/// [`client::logic::worldfx::smoke_max_index`], розжиг/гашение —
/// [`client::logic::worldfx::smoke_step`], точки привязки читаются из
/// `objcustom.cfg` (`SmokePoints`, `country.script:4189-4204`).
#[allow(clippy::too_many_arguments)] // рендер-системе нужны все эти ресурсы
pub fn sync_building_smoke(
    mut commands: Commands,
    game: Res<Game>,
    net: Option<Res<NetRes>>,
    fow: Res<FowRes>,
    game_dir: Res<crate::GameDirRes>,
    mut res_fx: ResMut<WorldFxRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    camera: Query<&Transform, With<Camera3d>>,
    mut tfs: Query<&mut Transform, Without<Camera3d>>,
    mut mats: Query<&mut MeshMaterial3d<StandardMaterial>>,
    mut vis: Query<&mut Visibility>,
) {
    let Some(net) = net else { return };
    let Some(world) = net.world() else {
        return;
    };
    let res = &mut *res_fx;
    let now = game.world_time;
    let view = camera.single().map_or(Quat::IDENTITY, |cam| cam.rotation);
    let tick = game.tick.unwrap_or(0);
    if res.smoke.len() < game.buildings.len() {
        res.smoke.resize_with(game.buildings.len(), || None);
    }
    for i in 0..res.smoke.len() {
        let b = game.buildings.get(i).filter(|b| b.alive && b.built);
        // Слот опустел, здание погибло или сменилось — снять дым.
        let stale = match (&res.smoke[i], b) {
            (Some(s), Some(b)) => s.generation != b.id.generation,
            (Some(_), None) => true,
            _ => false,
        };
        if stale {
            if let Some(s) = res.smoke[i].take() {
                despawn_puffs(&mut commands, s);
            }
        }
        let Some(b) = b else { continue };
        let class = world.building_classes.get(b.class as usize);
        // `bslowdeath` (`unit.script:467`) ставится ВСЕМ зданиям безусловно и
        // снимается точечно: стенам (`:2278`), украинским стенам и воротам
        // (`:2300`) и ШАХТАМ gol/iro/coa (`:2316`). Поля в ядре нет, поэтому
        // суррогат — ровно этот список, а не порог по hp: у шахты maxhp 2500,
        // и порог `maxhp > 1999` соврал бы, подняв ей `smokeHPMaxIntense` до
        // 1999 вместо 625 (дым «на всех точках» вместо примерно 60 %).
        let slow_death = class.is_some_and(|c| !c.is_wall() && c.usage != building::USAGE_MINE);
        let lit = res.smoke[i].as_ref().map_or(0, |s| s.lit);
        if !worldfx::smoke_active(b.hp as i64, b.maxhp as i64, lit, slow_death) {
            continue;
        }
        let sid = class.map(|c| c.sid.as_str()).unwrap_or_default();
        let points = smoke_points(res, &game_dir, b.class, sid);
        if points.is_empty() {
            continue; // у здания нет точек привязки — дыма не бывает
        }
        let count = points.len();
        let maxind = worldfx::smoke_max_index(b.hp as i64, b.maxhp as i64, count, slow_death);
        // Счётчик горящих точек двигается НЕ ЧАЩЕ РАЗА В ТИК МИРА: у оригинала
        // ветка живёт в состоянии `Nothing` объекта и исполняется раз в его
        // «прогресс-тик», а не в кадр (`nothing.inc:12`, `:58`). Кадров у нас
        // втрое больше тиков, и без этого гейта гашение точек при лечении
        // (`:85`, бросок 0.5) шло бы втрое быстрее оригинала. Остаток
        // расхождения — в том, что прогресс-тик объекта и тик мира не одно и
        // то же (см. note записи `client.world-effects`).
        let want = {
            let slot = res.smoke[i].get_or_insert_with(|| SmokeSlot {
                generation: b.id.generation,
                lit: 0,
                last_tick: tick,
                stepped_tick: tick,
                puffs: Vec::new(),
                rng: FxRng::new(worldfx::debris_seed(b.id)),
            });
            if tick != slot.stepped_tick {
                slot.stepped_tick = tick;
                // Розжиг — раз в семь тиков состояния (`nothing.inc:58`).
                let gate = tick.saturating_sub(slot.last_tick) >= worldfx::SMOKE_TICKS;
                let roll = slot.rng.next_f32();
                let next = worldfx::smoke_step(slot.lit, maxind, count, roll, gate);
                if gate {
                    slot.last_tick = tick;
                }
                slot.lit = next;
            }
            slot.lit.clamp(0, count as i32) as usize
        };
        // Гасим лишние точки (лечение здания, `nothing.inc:85-114`).
        while res.smoke[i].as_ref().is_some_and(|s| s.puffs.len() > want) {
            if let Some(p) = res.smoke[i].as_mut().and_then(|s| s.puffs.pop()) {
                commands.entity(p.fire).despawn();
                commands.entity(p.smoke).despawn();
            }
        }
        // Все локальные точки разделяют опору корпуса, даже на склоне.
        let origin = game.terrain.anchor(b.x, b.y, 0.);
        // Новые сущности из Commands попадут в Query лишь в следующем
        // кадре. Для обеих фаз дыма используем обзор в центре здания.
        let visibility = effect_visibility(&fow, b.x, b.y);
        // Зажигаем новые.
        while res.smoke[i].as_ref().is_some_and(|s| s.puffs.len() < want) {
            let k = res.smoke[i].as_ref().map_or(0, |s| s.puffs.len());
            let p = points[k];
            let mut rng = FxRng::new(worldfx::debris_seed(b.id) ^ now.as_nanos() as u64 ^ k as u64);
            rng.next_f32();
            let mirror = rng.next_f32() >= 0.5;
            let [flame, cloud] = fire::transforms(origin, p, view, mirror, 0);
            res.puff_images
                .get_or_insert_with(|| fire::textures(&mut images));
            let puff_mesh = res
                .puff_mesh
                .get_or_insert_with(|| meshes.add(Rectangle::new(1., 1.)))
                .clone();
            let fire_mat = material(res, &mut materials, MatKey::Fire(0));
            let smoke_mat = material(res, &mut materials, MatKey::Smoke(0));
            let fire = commands
                .spawn((
                    GameEnt,
                    Mesh3d(puff_mesh.clone()),
                    MeshMaterial3d(fire_mat),
                    NotShadowCaster,
                    flame,
                    visibility,
                ))
                .id();
            let smoke = commands
                .spawn((
                    GameEnt,
                    Mesh3d(puff_mesh),
                    MeshMaterial3d(smoke_mat),
                    NotShadowCaster,
                    cloud,
                    visibility,
                ))
                .id();
            if let Some(slot) = res.smoke[i].as_mut() {
                slot.puffs.push(Puff {
                    fire,
                    smoke,
                    born: now,
                    mirror,
                    frame: 0,
                });
            }
        }
        let mut updates = Vec::new();
        if let Some(slot) = res.smoke[i].as_mut() {
            for (k, puff) in slot.puffs.iter_mut().enumerate() {
                let p = points[k];
                let frame = fire::frame(now.saturating_sub(puff.born));
                let transforms = fire::transforms(origin, p, view, puff.mirror, frame);
                for (e, transform) in [puff.fire, puff.smoke].into_iter().zip(transforms) {
                    if let Ok(mut tf) = tfs.get_mut(e) {
                        tf.set_if_neq(transform);
                    }
                    if let Ok(mut v) = vis.get_mut(e) {
                        v.set_if_neq(visibility);
                    }
                }
                if frame != puff.frame {
                    let old = fire::buckets(puff.frame);
                    let new = fire::buckets(frame);
                    if old.0 != new.0 {
                        updates.push((puff.fire, MatKey::Fire(new.0)));
                    }
                    if old.1 != new.1 {
                        updates.push((puff.smoke, MatKey::Smoke(new.1)));
                    }
                    puff.frame = frame;
                }
            }
        }
        for (ent, key) in updates {
            let h = material(res, &mut materials, key);
            if let Ok(mut m) = mats.get_mut(ent) {
                m.0 = h;
            }
        }
    }
}

fn smoke_anchor(origin: Vec3, p: SmokePoint) -> Vec3 {
    origin + Vec3::new(p.x, p.height, p.y)
}

fn despawn_puffs(commands: &mut Commands, slot: SmokeSlot) {
    for p in slot.puffs {
        commands.entity(p.fire).despawn();
        commands.entity(p.smoke).despawn();
    }
}

/// Точки дыма класса из `objcustom.cfg` (лениво, один раз на класс; сам файл —
/// полтора мегабайта на 244 записи, поэтому читается один раз на матч).
fn smoke_points(
    res: &mut WorldFxRes,
    game_dir: &crate::GameDirRes,
    class: u16,
    sid: &str,
) -> Arc<[SmokePoint]> {
    if !res.points.contains_key(&class) {
        if res.objcustom.is_none() {
            res.objcustom = Some(
                game_dir
                    .0
                    .as_ref()
                    .and_then(|dir| {
                        std::fs::read_to_string(
                            dir.join("data")
                                .join("game")
                                .join("var")
                                .join("objcustom.cfg"),
                        )
                        .ok()
                    })
                    .unwrap_or_default(),
            );
        }
        let pts = res
            .objcustom
            .as_deref()
            .map(|raw| worldfx::smoke_points(raw, sid))
            .unwrap_or_default();
        res.points.insert(class, pts.into());
    }
    Arc::clone(&res.points[&class])
}

#[cfg(test)]
mod fog_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terrain_landing_and_dust_use_local_height_not_launch_height() {
        let mut map = sim::Map::open(16, 16);
        for z in 0..=16 {
            for x in 0..=16 {
                map.set_height(x, z, sim::Fx::from_num(x - 6));
            }
        }
        let relief = ReliefRes(Some(std::sync::Arc::new(
            crate::render::water::HeightField::from_map(&map),
        )));
        let origin = Vec3::new(8., relief.y(8., 4.), 4.);
        let p = SmokePoint {
            x: -4.,
            height: 1.,
            y: 0.,
            normal: [0.; 3],
        };
        assert_eq!(smoke_anchor(origin, p), Vec3::new(4., 3., 4.));

        let mut app = App::new();
        app.insert_resource(relief)
            .init_resource::<FowRes>()
            .init_resource::<Time>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_systems(Update, advance_debris);
        let mut state = WorldFxRes::default();
        for pos in [Vec3::new(4., -1., 4.), Vec3::new(8., 1., 4.)] {
            let ent = app.world_mut().spawn(Transform::default()).id();
            state.chunks.push(Chunk {
                ent,
                pos,
                vel: Vec3::ZERO,
                spin: Vec3::ZERO,
            });
        }
        app.insert_resource(state);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(1));
        app.update();
        let w = app.world();
        let state = w.resource::<WorldFxRes>();
        assert_eq!(state.chunks.len(), 1);
        assert_eq!(state.chunks[0].pos.x, 4.);
        assert_eq!(state.flashes.len(), 1);
        let ent = state.flashes[0].ent;
        assert!(w.get::<Mesh3d>(ent).is_none());
        assert_eq!(state.dust_positions().count(), 1);
        let dust = w.get::<Transform>(ent).unwrap();
        assert_eq!(dust.translation, Vec3::new(8., 2. + Y_DISC, 4.));
        for edge in [Vec3::X, Vec3::Y, Vec3::NEG_X, Vec3::NEG_Y] {
            let pos = dust.transform_point(edge);
            assert!((pos.y - w.resource::<ReliefRes>().y(pos.x, pos.z) - Y_DISC).abs() < 1e-5);
        }
    }

    #[test]
    fn debris_and_flashes_follow_match_rate_and_pause() {
        use std::time::Duration;
        for (rate, step) in [(14, 0.07_f32), (20, 0.1), (28, 0.14)] {
            let mut app = App::new();
            let mut net =
                NetRes::for_test_world(sim::World::new(1, sim::Map::open(32, 32), vec![]));
            net.test_set_tick_rate(rate);
            app.insert_resource(net)
                .init_resource::<Time>()
                .init_resource::<FowRes>()
                .init_resource::<ReliefRes>()
                .init_resource::<Assets<Mesh>>()
                .init_resource::<Assets<StandardMaterial>>()
                .add_systems(Update, advance_debris);
            crate::hostctl::tests::install(&mut app, crate::hostctl::HostMode::Solo);
            let mut state = WorldFxRes::default();
            let start = Vec3::new(8., 10., 8.);
            let ent = app
                .world_mut()
                .spawn((Transform::from_translation(start), Visibility::Inherited))
                .id();
            state.chunks.push(Chunk {
                ent,
                pos: start,
                vel: Vec3::X,
                spin: Vec3::Z,
            });
            for kind in [FlashKind::Grenade, FlashKind::Dust] {
                let ent = app
                    .world_mut()
                    .spawn((
                        Transform::from_scale(Vec3::splat(0.45)),
                        Visibility::Inherited,
                    ))
                    .id();
                state.flashes.push(Flash {
                    ent,
                    kind,
                    position: Vec3::ZERO,
                    age: 0.,
                    life: 1.792,
                    radius: 1.,
                    bucket: 0,
                });
            }
            app.insert_resource(state);
            for (paused, ms, steps) in [(false, 100, 1), (true, 1000, 1), (false, 100, 2)] {
                app.world()
                    .resource::<crate::hostctl::HostGuard>()
                    .0
                    .set_paused(paused);
                app.world_mut()
                    .resource_mut::<Time>()
                    .advance_by(Duration::from_millis(ms));
                app.update();
                let elapsed = steps as f32 * step;
                let state = app.world().resource::<WorldFxRes>();
                assert_eq!(state.chunks.len(), 1);
                let chunk = &state.chunks[0];
                let expected_y =
                    start.y - CHUNK_GRAVITY * step * step * if steps == 1 { 1. } else { 3. };
                assert!(chunk
                    .pos
                    .abs_diff_eq(Vec3::new(start.x + elapsed, expected_y, start.z), 1e-5));
                assert!(chunk
                    .vel
                    .abs_diff_eq(Vec3::new(1., -CHUNK_GRAVITY * elapsed, 0.), 1e-5));
                let tf = app.world().get::<Transform>(ent).unwrap();
                assert!((tf.rotation * Vec3::X)
                    .abs_diff_eq(Quat::from_rotation_z(elapsed) * Vec3::X, 1e-5));
                assert_eq!(state.flashes.len(), 2);
                for flash in &state.flashes {
                    assert!((flash.age - elapsed).abs() < 1e-6);
                    let tf = app.world().get::<Transform>(flash.ent).unwrap();
                    assert!(tf
                        .scale
                        .abs_diff_eq(Vec3::splat(0.45 + 0.55 * elapsed / flash.life), 1e-6));
                }
            }
        }
    }

    #[test]
    fn debris_spin_is_transverse_and_measured_in_radians() {
        let velocity = Vec3::new(3.0, 5.0, 4.0);
        let spin = debris_spin(velocity, 0.5);
        assert!(spin.abs_diff_eq(Vec3::new(4.8, 0.0, -3.6), 1e-6));
        assert!(spin.dot(velocity).abs() < 2e-6);
        assert_eq!(debris_spin(Vec3::Y, 0.5), Vec3::ZERO);
        assert_eq!(debris_spin(Vec3::X, 0.0), Vec3::NEG_Z * 2.0);

        // Ровно оборот за секунду. Четверти оборота ловят и неверный знак.
        let rate = debris_spin(Vec3::X, (TAU - 2.0) / 8.0);
        for fps in [20, 60] {
            let mut tf = Transform::IDENTITY;
            for expected in [Vec3::NEG_Y, Vec3::NEG_X, Vec3::Y, Vec3::X] {
                for _ in 0..fps / 4 {
                    rotate_debris(&mut tf, rate, 1.0 / fps as f32);
                }
                assert!((tf.rotation * Vec3::X).abs_diff_eq(expected, 1e-5));
            }
        }
    }
}
