//! Следы на земле. Из каждого показанного тика берём фактические разрывы,
//! а не исчезновение слота снаряда и не его первоначальную цель.

use crate::{fow::FowRes, game::Game, projectiles::ProjRes, scene::ReliefRes, GameDirRes, GameEnt};
use bevy::asset::RenderAssetUsages;
use bevy::image::{CompressedImageFormats, ImageSampler, ImageType};
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use client::logic::worldfx::FxRng;
use sim::class::EXPLMEDIA_GRASS;
use sim::map::TAG_TERRAIN;
use std::collections::{HashMap, VecDeque};
use std::path::Path;

// doexplode.inc:114–118, weapon.script:1204–1208,1233–1237.
const LIFE: u64 = 20 * sim::TICK_RATE as u64;
const VARIANTS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    center: Vec2,
    variant: usize,
    angle: f32,
}

pub fn snapshot(w: &sim::World) -> Vec<Mark> {
    let mut rng = FxRng::new(w.tick);
    w.projectile_impacts
        .iter()
        .filter_map(|impact| {
            if impact.media != EXPLMEDIA_GRASS && impact.collision_tag != TAG_TERRAIN {
                return None;
            }
            // weapon.script:448–454. Список привязан к SID, индексы зависят от каталога.
            let sid = &w.weapons.get(impact.weapon as usize)?.sid;
            matches!(
                sid.as_str(),
                "NUCL2P" | "NUCL2PTOW" | "NUCL2PKOR" | "NUCL3M" | "NUCL3MONO" | "NUCL3MONONEW"
            )
            .then(|| Mark {
                center: Vec2::new(impact.at.x.to_num(), impact.at.y.to_num()),
                variant: (rng.next_f32() * VARIANTS as f32) as usize,
                angle: rng.next_f32() * std::f32::consts::TAU,
            })
        })
        .collect()
}

struct Active {
    key: u64,
    born: u64,
    mark: Mark,
}

#[derive(Default)]
pub struct Timeline {
    tick: u64,
    next: u64,
    live: VecDeque<Active>,
}

impl Timeline {
    /// Тик текущего снимка интерполятора. В game::pump и push, и resync
    /// идут вместе с обновлением interp.curr, даже если следов нет.
    pub(crate) fn display_tick(&self) -> u64 {
        self.tick
    }

    pub fn resync(&mut self, tick: u64) {
        // Не проигрываем разрывы из загруженного снимка. Не переиспользуем
        // ключи, даже если между двумя кадрами мир успел смениться.
        self.live.clear();
        self.tick = tick;
    }

    pub fn push(&mut self, tick: u64, marks: Vec<Mark>) {
        if tick <= self.tick {
            return;
        }
        self.tick = tick;
        while self.live.front().is_some_and(|m| tick - m.born >= LIFE) {
            self.live.pop_front();
        }
        for mark in marks {
            self.live.push_back(Active {
                key: self.next,
                born: tick,
                mark,
            });
            self.next += 1;
        }
    }
}

// TXLifeColorEffect линейно снижает альфу с 1 до 0 за 20 с (docs/spec/explosions-and-env.md §6.1).
fn opacity(age: u64) -> f32 {
    LIFE.saturating_sub(age) as f32 / LIFE as f32
}

struct Drawn {
    entity: Entity,
    material: Handle<StandardMaterial>,
    age: u64,
}

#[derive(Default)]
pub struct Scene {
    textures: HashMap<usize, Option<Handle<Image>>>,
    drawn: HashMap<u64, Drawn>,
}

fn texture(dir: &Path, variant: usize, images: &mut Assets<Image>) -> Option<Handle<Image>> {
    let path = importer::decal::decal_texture(dir, &format!("groundexp{variant}"))?;
    let image = Image::from_buffer(
        &std::fs::read(path).ok()?,
        ImageType::Extension("dds"),
        CompressedImageFormats::all(),
        true,
        ImageSampler::Default,
        RenderAssetUsages::RENDER_WORLD,
    )
    .ok()?;
    Some(images.add(image))
}

fn material(texture: Handle<Image>, age: u64) -> StandardMaterial {
    StandardMaterial {
        base_color_texture: Some(texture),
        base_color: Color::WHITE.with_alpha(opacity(age)),
        // Прозрачный проход Bevy проверяет глубину без её записи.
        alpha_mode: AlphaMode::Blend,
        double_sided: true,
        cull_mode: None,
        unlit: true,
        ..default()
    }
}

// decals.lib:1262–1293 — квадрат 2 × 2 тайла. Сетка с шагом в полтайла
// следует за рельефом. Поля UV декали здания здесь не применяются.
fn patch(mark: Mark, relief: &ReliefRes) -> Mesh {
    let mut positions = Vec::with_capacity(25);
    let mut uvs = Vec::with_capacity(25);
    let mut indices = Vec::with_capacity(96);
    let rot = Mat2::from_angle(mark.angle);
    for j in 0..=4 {
        for i in 0..=4 {
            let uv = Vec2::new(i as f32, j as f32) / 4.0;
            let p = mark.center + rot * (uv * 2.0 - Vec2::ONE);
            positions.push([p.x, relief.y(p.x, p.y) + 0.01, p.y]);
            uvs.push(uv.to_array());
            if i < 4 && j < 4 {
                let a = j * 5 + i;
                indices.extend([a, a + 5, a + 6, a, a + 6, a + 1]);
            }
        }
    }
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; 25]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

#[allow(clippy::too_many_arguments)]
pub fn sync(
    mut commands: Commands,
    game: Res<Game>,
    relief: Res<ReliefRes>,
    fow: Res<FowRes>,
    dir: Res<GameDirRes>,
    mut projs: ResMut<ProjRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let timeline = &game.craters;
    let scene = &mut projs.craters;
    let first = timeline.live.front().map_or(timeline.next, |m| m.key);
    scene.drawn.retain(|&key, drawn| {
        if key < first {
            commands.entity(drawn.entity).despawn();
        }
        key >= first
    });
    let Some(dir) = dir.0.as_deref() else { return };
    for active in &timeline.live {
        let mark = active.mark;
        if !fow.shows_world(mark.center.x, mark.center.y) {
            if let Some(drawn) = scene.drawn.remove(&active.key) {
                commands.entity(drawn.entity).despawn();
            }
            continue;
        }
        let age = timeline.tick - active.born;
        if let Some(drawn) = scene.drawn.get_mut(&active.key) {
            if drawn.age != age {
                if let Some(mut mat) = materials.get_mut(&drawn.material) {
                    mat.base_color.set_alpha(opacity(age));
                }
                drawn.age = age;
            }
            continue;
        }
        let Some(tex) = scene
            .textures
            .entry(mark.variant)
            .or_insert_with(|| texture(dir, mark.variant, &mut images))
        else {
            continue;
        };
        let material = materials.add(material(tex.clone(), age));
        let entity = commands
            .spawn((
                GameEnt,
                Mesh3d(meshes.add(patch(mark, &relief))),
                MeshMaterial3d(material.clone()),
                NotShadowCaster,
            ))
            .id();
        scene.drawn.insert(
            active.key,
            Drawn {
                entity,
                material,
                age,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::class::{EXPLMEDIA_BUILDING, EXPLMEDIA_WATER};
    use sim::map::{TAG_BUILDING, TAG_NONE, TAG_WATER};
    use sim::projectile::ProjectileImpact;
    use sim::weapon::*;
    use sim::{Map, V2};

    fn impact(weapon: u16, media: u8, collision_tag: u8) -> ProjectileImpact {
        ProjectileImpact {
            source: None,
            at: V2::new(7.into(), 11.into()),
            weapon,
            media,
            collision_tag,
        }
    }

    #[test]
    fn only_six_sids_and_eligible_ground_leave_marks() {
        let mut w = sim::World::new(1, Map::open(64, 64), Vec::new());
        for weapon in 0..w.weapons.len() as u16 {
            w.projectile_impacts = vec![impact(weapon, EXPLMEDIA_GRASS, TAG_NONE)];
            assert_eq!(
                !snapshot(&w).is_empty(),
                matches!(
                    weapon,
                    W_NUCL2P | W_NUCL2PTOW | W_NUCL2PKOR | W_NUCL3M | W_NUCL3MONO | W_NUCL3MONONEW
                )
            );
        }
        w.projectile_impacts = vec![
            impact(W_NUCL2P, EXPLMEDIA_WATER, TAG_WATER),
            impact(W_NUCL2P, EXPLMEDIA_BUILDING, TAG_BUILDING),
            impact(W_NUCL2P, EXPLMEDIA_BUILDING, TAG_TERRAIN),
        ];
        let marks = snapshot(&w);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].center, Vec2::new(7., 11.));
    }

    #[test]
    fn repeatable_variants_and_rotation_without_advancing_world() {
        let mut w = sim::World::new(1, Map::open(64, 64), Vec::new());
        w.projectile_impacts = vec![impact(W_NUCL3M, EXPLMEDIA_GRASS, TAG_NONE); 256];
        let marks = snapshot(&w);
        assert_eq!(marks, snapshot(&w));
        let mut variants = [false; 4];
        for m in marks {
            variants[m.variant] = true;
            assert!((0.0..std::f32::consts::TAU).contains(&m.angle));
        }
        assert_eq!(variants, [true; 4]);
    }

    #[test]
    fn shown_ticks_survive_batching_but_not_resync_or_expiry() {
        let mut t = Timeline::default();
        let mark = Mark {
            center: Vec2::ZERO,
            variant: 2,
            angle: 0.,
        };
        t.push(1, vec![mark]);
        t.push(1, vec![mark]);
        t.push(2, vec![mark, mark]);
        t.push(400, vec![]);
        assert_eq!(t.live.len(), 3);
        t.push(401, vec![]);
        assert_eq!(t.live.len(), 2);
        assert_eq!(t.live[0].key, 1);
        t.resync(3);
        t.push(3, vec![mark]);
        assert!(t.live.is_empty());
        t.push(4, vec![mark]);
        assert_eq!(t.live[0].key, 3);
        t.push(900, vec![]);
        assert!(t.live.is_empty());
    }

    #[test]
    fn transparent_non_looping_ground_material() {
        let mat = material(Handle::default(), 0);
        assert_eq!(mat.alpha_mode, AlphaMode::Blend);
        assert!(mat.cull_mode.is_none());
        assert_eq!(mat.base_color.alpha(), 1.);
        assert_eq!(opacity(200), 0.5);
        assert_eq!(opacity(400), 0.);
        assert_eq!(opacity(401), 0.);
    }
}
