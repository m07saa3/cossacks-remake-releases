//! Монгольфьер. Источник известен только до тика завершения, а факт
//! завершения — после него. Декорация не читает флаг раскрытия карты.
use super::*;
use bevy::camera::visibility::NoFrustumCulling;
use client::logic::balloon::{self as path, Phase};
use sim::building::{self, Footprint};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Launch {
    owner: u8,
    class: u16,
    upgrade: u16,
    tick: u64,
    center: (f32, f32),
}

/// Снимок перед poll_paced(1), в том числе между двумя тиками одного кадра.
/// Без заказа нет объекта (player.script:1924–1925,2651–2657).
pub(crate) fn pending(world: &sim::World) -> Vec<Launch> {
    world
        .buildings
        .iter()
        .filter_map(|b| {
            let order = b.upgrade?;
            let def = world.upgrade_defs.get(order.def as usize)?;
            if !b.alive
                || !b.built
                || def.itype != sim::upgrade::upg_type::BALLOON
                || !def.is_done_at(order.ticks.saturating_add(1))
            {
                return None;
            }
            let p = b.pos();
            Some(Launch {
                owner: b.owner,
                class: b.class,
                upgrade: order.def,
                tick: world.tick,
                center: (p.x.to_num(), p.y.to_num()),
            })
        })
        .collect()
}

impl Launch {
    pub(crate) fn confirmed(self, world: &sim::World) -> bool {
        // upgrade::apply пишет номер тика до его инкремента.
        self.tick < world.tick
            && world.upgrade_done_tick(self.owner, self.upgrade) == Some(self.tick)
    }

    fn origin(self, world: &sim::World, radius: f32) -> Vec2 {
        // collision2x2.prop, misc.script:5112–5142. Проверяем ресурсы,
        // рельеф и занятость на том же тике, на котором завершился заказ.
        let footprint = Footprint::rect(2, 2);
        path::search_place(self.center, radius, |x, z| {
            let anchor = building::half_cell_of(V2::new(Fx::from_num(x), Fx::from_num(z)));
            world.check_tower_site(&footprint, anchor).is_ok()
        })
        .into()
    }
}

/// Габариты мест исследования на время сессии. Только кадровый поток
/// читает .prop, до передачи первого бюджета симуляции.
pub(crate) struct Sites(Vec<(u16, f32)>);

impl Sites {
    pub(crate) fn load(world: &sim::World, dir: &Path) -> Self {
        // upgrade.rs:356–366 связывает класс здания с местом исследования.
        let places: std::collections::BTreeSet<_> = world
            .upgrade_defs
            .iter()
            .filter(|d| d.itype == sim::upgrade::upg_type::BALLOON)
            .map(|d| d.place.as_str())
            .collect();
        let sizes = world
            .building_classes
            .iter()
            .enumerate()
            .filter(|(_, c)| places.contains(c.sid.as_str()))
            .filter_map(|(i, c)| {
                let shape = importer::load_shape(dir, importer::RACE_BUILDINGS, &c.sid).ok()?;
                let radius = shape
                    .aabb_min
                    .into_iter()
                    .chain(shape.aabb_max)
                    .map(f32::abs)
                    .fold(0., f32::max);
                Some((i as u16, radius))
            })
            .collect();
        Self(sizes)
    }

    pub(crate) fn completed(
        &self,
        world: &sim::World,
        pending: Vec<Launch>,
    ) -> Vec<(Launch, Vec2)> {
        pending
            .into_iter()
            .filter(|l| l.confirmed(world))
            .filter_map(|l| {
                let &(_, radius) = self.0.iter().find(|(class, _)| *class == l.class)?;
                Some((l, l.origin(world, radius)))
            })
            .collect()
    }
}

#[derive(Default)]
pub(crate) struct Flights {
    tick: u64,
    launches: Vec<(Launch, Vec2)>,
}

impl Flights {
    pub(crate) fn push(&mut self, tick: u64, launches: Vec<(Launch, Vec2)>) {
        self.tick = tick;
        for (launch, origin) in launches {
            if !self.launches.iter().any(|(l, _)| *l == launch) {
                self.launches.push((launch, origin));
            }
        }
    }

    pub(crate) fn resync(&mut self, tick: u64, world: Option<&sim::World>) {
        self.tick = tick;
        // При реджойне впервые у нас нет позиции уже исчезнувшей академии.
        // Не подменяем её произвольным зданием и не повторяем старт по флагу.
        self.launches
            .retain(|(l, _)| l.tick < tick && world.is_some_and(|w| l.confirmed(w)));
    }
}

pub(crate) struct Models {
    parts: [importer::UnitModel; 2],
    texture: Handle<Image>,
}

impl Models {
    fn load(dir: &Path, images: &mut Assets<Image>) -> Option<Self> {
        let parts = ["balloon", "balloona"]
            .map(|sid| importer::load_model(dir, importer::RACE_MISC, sid).ok());
        let [Some(body), Some(ropes)] = parts else {
            return None;
        };
        let parts = [body, ropes];
        for m in &parts {
            if m.frames.len() <= path::FLY.last as usize
                || m.frames.iter().any(|v| v.len() != m.uvs.len())
            {
                return None;
            }
        }
        let image = decode_texture(parts[0].texture_path.as_deref()?, "balloon")?;
        Some(Self {
            parts,
            texture: images.add(image),
        })
    }
}

// Одна динамическая сетка на видимую часть. afpLinear у обоих актёров.
// Первая поза .osm служебная, циклы .aaf адресуют абсолютные индексы.
fn morph(m: &importer::UnitModel, mesh: &mut Mesh, phase: Phase, seconds: f32) {
    let clip = phase.cycle();
    let seconds = if phase.looped() {
        seconds.rem_euclid(clip.secs())
    } else {
        seconds
    };
    let progress = seconds / path::FRAME_SECS;
    let index = clip.first + (progress.floor() as u32).min(clip.frames() - 1);
    let next = if phase.looped() && index == clip.last {
        clip.first
    } else {
        (index + 1).min(clip.last)
    };
    let positions: Vec<_> = m.frames[index as usize]
        .iter()
        .zip(&m.frames[next as usize])
        .map(|(a, b)| {
            let p = Vec3::from(*a).lerp(Vec3::from(*b), progress.fract());
            to_world(p.to_array(), [path::SCALE; 3])
        })
        .collect();
    let normals = importer::smooth_normals(&positions, &m.indices);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
}

fn node(i: u32) -> Vec2 {
    path::fly_node((0., 0.), i).0.into()
}

/// Клиентская интерполяция между узлами onaclanimationfloat.inc:36–76.
/// Время прохождения ребра оценено по скорости его начального узла.
fn drift(t: f32, seed: u32) -> Transform {
    let radial_secs = path::FLY_RADIUS / path::FLY_SPEED;
    let xz = if t < radial_secs {
        node(1) * (t / radial_secs)
    } else {
        let step = node(2).distance(node(1)) / (path::FLY_SPEED * path::FLY_RING_SPEED_FACTOR);
        let k = (t - radial_secs) / step;
        let i = k.floor() as u32 % path::FLY_RING_NODES;
        node(i + 1).lerp(node((i + 1) % path::FLY_RING_NODES + 1), k.fract())
    };
    // Локальная фаза без вмешательства в RNG мира. Диапазоны и варианты
    // из onaclanimationfloat.inc:7–26, точная форма кривой движка неизвестна.
    let mut state = seed;
    let mut sample = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state >> 8) as f32 / 16777216.
    };
    let time = t + sample();
    let roll = ((0.5 - sample()) * 10.).to_radians();
    let amps = [(); 3].map(|_| 0.3 + (0.5 - sample()) * 0.2);
    let mut wave = |i: usize, freq: f32, shift: f32| {
        let p = time * freq + shift * std::f32::consts::PI;
        amps[i]
            * match (sample() * 5.) as u8 {
                0 => 0.,
                1 | 2 => p.sin(),
                _ => p.cos(),
            }
    };
    Transform::from_xyz(
        xz.x + wave(0, 2., 0.1),
        wave(1, 0.5, 0.2),
        xz.y + wave(2, 2., 0.1),
    )
    .with_rotation(Quat::from_rotation_y(roll))
}

#[derive(Component)]
pub(crate) struct Balloon {
    launch: Launch,
    child: bool,
    shown: Option<f32>,
}

type BalloonPart = (
    Entity,
    &'static mut Balloon,
    &'static Mesh3d,
    &'static MeshMaterial3d<TintedMaterial>,
    &'static mut Transform,
    &'static mut Visibility,
);

#[allow(clippy::too_many_arguments)]
pub(crate) fn sync(
    mut commands: Commands,
    game: Res<Game>,
    dir: Res<GameDirRes>,
    fow: Res<FowRes>,
    mut models: Local<Option<Option<Models>>>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<TintedMaterial>>,
    mut balloons: Query<BalloonPart>,
) {
    let flights = &game.flights;
    if flights.launches.is_empty() && balloons.is_empty() {
        return;
    }
    let Some(dir) = dir.0.as_deref() else {
        return;
    };
    let Some(models) = models.get_or_insert_with(|| Models::load(dir, &mut images)) else {
        return;
    };
    for (e, part, ..) in &balloons {
        if !flights.launches.iter().any(|(l, _)| *l == part.launch) {
            commands.entity(e).despawn();
        }
    }
    for &(launch, origin) in &flights.launches {
        let age = ((flights.tick - launch.tick - 1) as f32 + game.alpha) / sim::TICK_RATE as f32;
        let (phase, t) = Phase::at(age);
        let mut pose = if phase == Phase::Fly {
            drift(t, (launch.tick as u32).wrapping_add(launch.owner as u32))
        } else {
            Transform::IDENTITY
        };
        let existing = balloons.iter().any(|(_, b, ..)| b.launch == launch);
        pose.translation += Vec3::new(origin.x, 0., origin.y);
        let visible = fow.shows(launch.owner, pose.translation.x, pose.translation.z);
        if !existing {
            for (i, m) in models.parts.iter().enumerate() {
                let child = i == 1;
                if child && !phase.children_visible() {
                    continue;
                }
                let mut base = building_material(Some(models.texture.clone()));
                let mut extension =
                    BuildingSurface::from_model(m).tint(game.color_of(launch.owner));
                if child {
                    base.alpha_mode = AlphaMode::Premultiplied;
                    extension.ghost.x = phase.children_alpha(t);
                }
                let mut mesh = Mesh::new(
                    PrimitiveTopology::TriangleList,
                    RenderAssetUsages::default(),
                );
                mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, m.uvs.clone());
                mesh.insert_indices(Indices::U32(m.indices.clone()));
                morph(m, &mut mesh, phase, t);
                commands.spawn((
                    GameEnt,
                    NoFrustumCulling,
                    Balloon {
                        launch,
                        child,
                        shown: Some(age),
                    },
                    Mesh3d(meshes.add(mesh)),
                    MeshMaterial3d(materials.add(TintedMaterial { base, extension })),
                    pose,
                    if visible {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    },
                ));
            }
            continue;
        }
        for (e, mut b, mesh, mat, mut transform, mut visibility) in &mut balloons {
            if b.launch != launch {
                continue;
            }
            if b.child && !phase.children_visible() {
                commands.entity(e).despawn();
                continue;
            }
            visibility.set_if_neq(if visible {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            });
            if !visible || b.shown == Some(age) {
                continue;
            }
            b.shown = Some(age);
            transform.set_if_neq(pose);
            if let Some(mut mesh) = meshes.get_mut(&mesh.0) {
                morph(&models.parts[b.child as usize], &mut mesh, phase, t);
            }
            if b.child && phase == Phase::Rope {
                let Some(mut mat) = materials.get_mut(&mat.0) else {
                    continue;
                };
                mat.extension.ghost.x = phase.children_alpha(t);
            }
        }
    }
}

#[cfg(test)]
mod tests;
