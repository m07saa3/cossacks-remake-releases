//! Самостоятельная створка ворот. Меш и длительности берём из модели игрока.
//! Состояние хранится только в слоте сцены, коллизии меняет ядро.
use super::*;
use std::path::Path;

// Interval = 33 мс (refobj.actor:82), IntervalFactor = 4
// (building.inc/ontagstates.inc:221,234). Округление частного — anim-orphans §10.
fn period_ms(interval: u32, factor: f32) -> u32 {
    if factor > 0.0 {
        (interval as f32 / factor).round_ties_even() as u32
    } else {
        0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Clip {
    first: usize,
    last: usize,
}

pub(super) struct Clips {
    open: Clip,
    close: Clip,
}

impl Clips {
    pub(super) fn from_model(m: &importer::UnitModel) -> Option<Self> {
        let range = |name: &str| {
            let c = m
                .cycles
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(name))?;
            let first = c.start as usize;
            let last = c.end as usize;
            (first <= last && last < m.frames.len()).then_some(Clip { first, last })
        };
        Some(Self {
            open: range("open")?,
            close: range("close")?,
        })
    }
}

pub(super) struct DoorAssets {
    pub(super) anim: AnimAssets,
    pub(super) clips: Clips,
}

fn world_rotation(roll: i32) -> Quat {
    // GameObjectRollByHandle поворачивает вокруг DefaultDirection, а не
    // задаёт DefaultRollAngle корпуса. Up в Bevy идёт от +X к +Z
    // (building-anim §3.5, 0x004cb28b–c3 и 0x004a488b–4a48e0).
    Quat::from_rotation_y(((90 - roll) as f32).to_radians())
}

#[derive(Default)]
struct Playback {
    open: bool,
    started_ms: Option<f64>,
    advanced: usize,
}

impl Playback {
    fn frame(&mut self, clips: &Clips, open: bool, now_ms: f64) -> usize {
        // ResetFrameAnimationBlend перед каждым переключением, без смешения
        // (building.inc/ontagstates.inc:215–234).
        if self.open != open {
            self.open = open;
            self.started_ms = Some(now_ms);
            self.advanced = 0;
        }
        let Some(start) = self.started_ms else {
            // При первом показе закрытой створки принимаем кадр меша
            // (aamNone, building-anim §7 п.3). Открытый снимок — уже конец open.
            return if open { clips.open.last } else { 0 };
        };
        let clip = if open { clips.open } else { clips.close };
        // 0x00552522–53: накопитель срабатывает строго выше 1. Вычитаем
        // только уже сыгранные кадры, сохраняя дробь и отложенную единицу.
        let phase = (now_ms - start) / f64::from(period_ms(33, 4.0));
        if phase - self.advanced as f64 > 1.0 {
            self.advanced = (phase as usize).min(clip.last - clip.first);
        }
        clip.first + self.advanced
    }
}

pub(super) struct Door {
    entity: Entity,
    sid: &'static str,
    playback: Playback,
    frame: usize,
}

impl Door {
    pub(super) fn update(
        &mut self,
        commands: &mut Commands,
        res: &mut BuildingRes,
        materials: &mut Assets<TintedMaterial>,
        open: bool,
        now_ms: f64,
        new_color: Option<u8>,
    ) {
        let Some(Some(a)) = res.doors.get(self.sid) else {
            return;
        };
        let frame = self.playback.frame(&a.clips, open, now_ms);
        if self.frame != frame {
            self.frame = frame;
            commands
                .entity(self.entity)
                .insert(Mesh3d(a.anim.frames[frame].clone()));
        }
        if let Some(color) = new_color {
            let mat = tinted(
                res,
                materials,
                a.anim.texture.clone(),
                a.anim.surface,
                color,
            );
            commands.entity(self.entity).insert(MeshMaterial3d(mat));
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn(
    commands: &mut Commands,
    res: &mut BuildingRes,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
    materials: &mut Assets<TintedMaterial>,
    dir: &Path,
    winter: bool,
    parent: Entity,
    parent_rot: Quat,
    parent_scale: f32,
    gate_sid: &str,
    variation: u8,
    color: u8,
    open: bool,
) -> Option<Door> {
    let (sid, roll) = detail::gate_door(gate_sid, variation)?;
    let a = res
        .doors
        .entry(sid)
        .or_insert_with(|| warm::build_door(dir, sid, winter, meshes, images))
        .as_ref()?;
    let mut playback = Playback { open, ..default() };
    let frame = playback.frame(&a.clips, open, 0.0);
    let mesh = a.anim.frames[frame].clone();
    let texture = a.anim.texture.clone();
    let surface = a.anim.surface;
    let material = tinted(res, materials, texture, surface, color);
    let entity = commands
        .spawn((
            GameEnt,
            ScaffoldEnt,
            Mesh3d(mesh),
            MeshMaterial3d(material),
            // ParentToChildAbsolute: компенсируем уже повёрнутый корпус.
            Transform::from_rotation(parent_rot.inverse() * world_rotation(roll))
                .with_scale(Vec3::splat(parent_scale)),
            Visibility::Inherited,
            ChildOf(parent),
        ))
        .id();
    Some(Door {
        entity,
        sid,
        playback,
        frame,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn door_variants_select_absolute_roll() {
        for (sid, child, rolls) in [
            ("eursga", "eurdoor", [45, -45, 0, 90]),
            ("ukrwga", "ukrdoor", [45, -45, 0, 90]),
            ("tursga", "turdoor", [90, 0, 45, 135]),
            ("russga", "rusdoor", [90, 0, 45, 135]),
        ] {
            for (variation, roll) in (14..=17).zip(rolls) {
                assert_eq!(detail::gate_door(sid, variation), Some((child, roll)));
            }
            for variation in [0, 13, 18] {
                assert!(detail::gate_door(sid, variation).is_none());
            }
        }
        assert!(detail::gate_door("mis", 14).is_none());
    }

    #[test]
    fn door_frame_period_divides_the_interval() {
        assert_eq!(period_ms(33, 4.0), 8);
        assert_eq!(period_ms(33, 1.0), 33);
        assert_eq!(period_ms(33, 0.8), 41);
        assert_eq!(period_ms(33, 0.0), 0);
        assert_eq!(period_ms(33, 2.0), 16);
    }

    #[test]
    fn door_restarts_holds_and_respects_each_clip() {
        let clips = Clips {
            open: Clip { first: 1, last: 70 },
            close: Clip {
                first: 40,
                last: 140,
            },
        };
        let mut p = Playback::default();
        assert_eq!(p.frame(&clips, false, 250.0), 0);
        assert_eq!(p.frame(&clips, true, 300.0), 1);
        assert_eq!(p.frame(&clips, true, 307.99), 1);
        assert_eq!(p.frame(&clips, true, 308.0), 1);
        assert_eq!(p.frame(&clips, true, 316.0), 3);
        assert_eq!(p.frame(&clips, true, 324.0), 3);
        assert_eq!(p.frame(&clips, true, 325.0), 4);
        assert_eq!(p.frame(&clips, true, 332.0), 4);
        assert_eq!(p.frame(&clips, true, 333.0), 5);
        assert_eq!(p.frame(&clips, true, 852.0), 70);
        assert_eq!(p.frame(&clips, true, 999.0), 70);
        assert_eq!(p.frame(&clips, false, 1000.0), 40);
        assert_eq!(p.frame(&clips, false, 1008.0), 40);
        assert_eq!(p.frame(&clips, false, 1009.0), 41);
        assert_eq!(p.frame(&clips, false, 1050.0), 46);
        assert_eq!(p.frame(&clips, true, 1050.0), 1);
        assert_eq!(p.frame(&clips, false, 1100.0), 40);
        assert_eq!(p.frame(&clips, false, 1908.0), 140);
        let mut p = Playback {
            open: true,
            ..default()
        };
        assert_eq!(p.frame(&clips, true, 1234.0), 70);
    }

    #[test]
    fn door_models_have_real_cycles_and_materials() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        for (sid, last, close) in [
            ("eurdoor", 100, 100),
            ("rusdoor", 70, 40),
            ("ukrdoor", 70, 70),
            ("turdoor", 70, 70),
        ] {
            let m = importer::load_building(&dir, sid).unwrap();
            let clips = Clips::from_model(&m).unwrap();
            assert_eq!(clips.open, Clip { first: 1, last });
            assert_eq!(
                clips.close,
                Clip {
                    first: close,
                    last: last * 2
                }
            );
            assert!(m.texture_path.is_some());
            assert_ne!(m.frames[0], m.frames[last]);
            let mut p = Playback::default();
            assert_eq!(p.frame(&clips, true, 0.0), 1);
            assert_eq!(p.frame(&clips, true, (last - 1) as f64 * 8.0), last);
            assert!(m.frames[0]
                .iter()
                .zip(&m.frames[2 * last])
                .all(|(a, b)| Vec3::from(*a).distance(Vec3::from(*b)) < 0.001));
        }
    }

    #[test]
    fn door_fits_each_opening_and_lives_with_the_parent() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let mut world = World::new();
        let mut res = BuildingRes::default();
        let mut meshes = Assets::default();
        let mut images = Assets::default();
        let mut materials = Assets::default();
        for gate in ["eursga", "ukrwga", "russga", "tursga"] {
            for v in 14..=17 {
                let parent = world.spawn_empty().id();
                let body = importer::load_building(&dir, &format!("{gate}_{v}")).unwrap();
                let rot = wall_variation_rotation(v);
                let mut door = spawn(
                    &mut world.commands(),
                    &mut res,
                    &mut meshes,
                    &mut images,
                    &mut materials,
                    &dir,
                    false,
                    parent,
                    rot,
                    body.scale.uniform(),
                    gate,
                    v,
                    1,
                    false,
                )
                .unwrap();
                world.flush();
                let tr = world.get::<Transform>(door.entity).unwrap();
                let world_axis = rot * tr.transform_point(Vec3::Z);
                let roll = (detail::gate_door(gate, v).unwrap().1 as f32).to_radians();
                let expected = Vec3::new(roll.cos(), 0.0, roll.sin()) * body.scale.uniform();
                assert!(
                    world_axis.distance(expected) < 1e-6,
                    "{gate} {v}: {world_axis:?}"
                );
                if v == 14 {
                    assert!((world_axis.length() - 0.33333).abs() < 1e-6);
                }
                let a = res.doors[door.sid].as_ref().unwrap();
                let m = importer::load_building(&dir, door.sid).unwrap();
                let (min, max) = m.frames[0]
                    .iter()
                    .map(|p| tr.transform_point(Vec3::from(to_world(*p, [1.; 3]))))
                    .fold((Vec3::MAX, Vec3::MIN), |(a, b), p| (a.min(p), b.max(p)));
                let size = max - min;
                // Закрытая створка в координатах корпуса идёт вдоль проёма,
                // шириной в 2–3 тайла. Не должна пересекать стену поперёк.
                assert!(
                    (2.0..3.0).contains(&size.x) && size.z < 0.25,
                    "{gate} {v}: {size:?}"
                );
                let end = a.anim.frames[a.clips.open.last].clone();
                let last = a.clips.open.last;
                for t in [0., 1000.] {
                    door.update(
                        &mut world.commands(),
                        &mut res,
                        &mut materials,
                        true,
                        t,
                        Some(2),
                    );
                    world.flush();
                }
                assert_eq!(door.frame, last);
                assert_eq!(world.get::<Mesh3d>(door.entity).unwrap().0, end);
                world.despawn(parent);
                assert!(world.get_entity(door.entity).is_err());
            }
        }
        assert_eq!(res.doors.len(), 4);
    }
}
