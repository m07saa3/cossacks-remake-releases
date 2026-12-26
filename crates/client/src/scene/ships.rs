//! Жизненный цикл сменных корпусов. Слоты сцены отделены от живых юнитов.
use super::*;
use crate::render::naval;
use client::logic::{naval::Naval, UnitView};

#[derive(Default)]
pub(super) struct Ramp {
    open: bool,
    closed_at: Option<f32>,
}

pub(super) fn closing(
    ramps: &mut HashMap<sim::UnitId, Ramp>,
    unit: UnitView,
    time: f32,
) -> Option<f32> {
    let Naval::Ferry { open, .. } = unit.naval else {
        return None;
    };
    let ramp = ramps.entry(unit.id).or_default();
    if open != ramp.open {
        ramp.open = open;
        ramp.closed_at = (!open).then_some(time);
    }
    ramp.closed_at.map(|at| time - at)
}

pub(super) struct Stage {
    class: u16,
    stage: usize,
    slot: u32,
    root: Entity,
}

impl Stage {
    fn release(self, commands: &mut Commands, vat: &mut VatRes) {
        if let Some(parts) = vat.stage(self.class, self.stage) {
            parts.release(self.slot);
        }
        commands.entity(self.root).despawn();
    }
}

fn display<K: Eq + std::hash::Hash + Copy>(
    commands: &mut Commands,
    vat: &mut VatRes,
    stages: &mut HashMap<K, Stage>,
    key: K,
    model: (u16, usize),
    tf: Transform,
    color: u8,
) {
    let (class, stage) = model;
    if stages
        .get(&key)
        .is_some_and(|s| s.class != class || s.stage != stage)
    {
        stages.remove(&key).unwrap().release(commands, vat);
    }
    let Some(parts) = vat.stage(class, stage) else {
        return;
    };
    let instance = stages.entry(key).or_insert_with(|| {
        let slot = parts.alloc();
        let root = commands.spawn((GameEnt, tf, Visibility::Inherited)).id();
        for part in parts.fixed() {
            let child = commands
                .spawn((
                    Mesh3d(part.mesh.clone()),
                    MeshMaterial3d(part.material.clone()),
                    MeshTag(slot),
                    Transform::IDENTITY,
                    part.aabb,
                ))
                .id();
            commands.entity(root).add_child(child);
        }
        Stage {
            class,
            stage,
            slot,
            root,
        }
    });
    parts.write(instance.slot, vat_instance(None, color as f32));
    commands.entity(instance.root).insert(tf);
}

fn cleanup<K: Eq + std::hash::Hash + Copy>(
    commands: &mut Commands,
    vat: &mut VatRes,
    stages: &mut HashMap<K, Stage>,
    active: &HashSet<K>,
) {
    let expired: Vec<_> = stages
        .keys()
        .copied()
        .filter(|key| !active.contains(key))
        .collect();
    for key in expired {
        stages.remove(&key).unwrap().release(commands, vat);
    }
}

pub(super) fn sync_wrecks(
    commands: &mut Commands,
    scene: &mut SceneRes,
    vat: &mut VatRes,
    game: &Game,
) {
    let mut active = HashSet::new();
    for corpse in &game.interp.corpses {
        let Some(surface) = corpse.water_surface else {
            continue;
        };
        let stage = if corpse.age < 10. { 4 } else { 5 };
        let sink = ((corpse.age - 20.) / 35.).clamp(0., 1.) * 6.25;
        let tf = Transform::from_xyz(corpse.x, surface - sink, corpse.y)
            .with_rotation(Quat::from_rotation_y(corpse.yaw));
        display(
            commands,
            vat,
            &mut scene.wrecks,
            corpse.key,
            (corpse.class, stage),
            tf,
            game.color_of(corpse.owner),
        );
        active.insert(corpse.key);
    }
    cleanup(commands, vat, &mut scene.wrecks, &active);
}

pub fn sync_shipyards(
    mut commands: Commands,
    game: Res<Game>,
    net: Res<NetRes>,
    mut scene: ResMut<SceneRes>,
    mut vat: ResMut<VatRes>,
    mut gizmos: Gizmos,
    fow: Res<FowRes>,
) {
    for (i, unit) in game.interp.curr.iter().enumerate() {
        let Some(height) = unit.naval.surface() else {
            continue;
        };
        if !unit.walking || !unit.alive || unit.hidden {
            continue;
        }
        let Some((x, z)) = game.interp.pos(i, game.alpha) else {
            continue;
        };
        if !fow.shows(unit.owner, x, z) {
            continue;
        }
        let direction = Vec3::new(unit.facing.0, 0., unit.facing.1);
        let side = direction.cross(Vec3::Y);
        let stern = Vec3::new(x, height + 0.025, z) - direction * unit.radius * 1.6;
        // Короткие расходящиеся полосы пены в спутном следе.
        for sign in [-1., 1.] {
            let start = stern + side * (sign * unit.radius * 0.4);
            let end = stern - direction * (unit.radius * 2.4) + side * (sign * unit.radius * 1.5);
            gizmos.line_gradient(
                start,
                end,
                Color::srgba(0.8, 0.95, 1., 0.5),
                Color::srgba(0.8, 0.95, 1., 0.),
            );
        }
    }
    let mut active = HashSet::new();
    if let Some(world) = net.world() {
        for view in &game.buildings {
            let Some(port) = world.building(view.id).filter(|b| b.built) else {
                continue;
            };
            let Some(order) = port.orders.first().filter(|o| o.progress > 0) else {
                continue;
            };
            let class = &world.classes[order.class as usize];
            if !class.is_water() {
                continue;
            }
            let Some(offset) = naval::offset(&class.sid) else {
                continue;
            };
            let need = sim::production::hire_ticks_for(world, port.owner, order.class);
            let Some(stage) = sim::naval::ship_dummy_stage(order.progress, need) else {
                continue;
            };
            let center = sim::production::exit_point(world, view.id.index as usize);
            let height = world
                .map
                .water_surface_at(center)
                .unwrap_or_else(sim::map::water_field_y_offset);
            let tf = Transform::from_xyz(
                center.x.to_num(),
                height.to_num::<f32>() + offset,
                center.y.to_num(),
            )
            .with_rotation(Quat::from_rotation_y(-std::f32::consts::FRAC_PI_4));
            display(
                &mut commands,
                &mut vat,
                &mut scene.shipyards,
                view.id,
                (order.class, stage as usize),
                tf,
                game.color_of(port.owner),
            );
            active.insert(view.id);
        }
    }
    cleanup(&mut commands, &mut vat, &mut scene.shipyards, &active);
}
