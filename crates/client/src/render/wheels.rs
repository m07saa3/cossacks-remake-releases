//! Локальное качение дочерних мешей (N-C56, artillery-wheels.md §§3.3–3.4).

use bevy::prelude::*;

#[derive(Clone, Copy)]
pub(crate) struct Mount {
    offset: Vec3,
    radians_per_tile: Vec3,
}

impl Mount {
    pub(crate) fn for_part(parent: &str, child: &str, scale: [f32; 3]) -> Option<Self> {
        // units/unit.inc/initial.inc:72–152. Идентификатор части, а не индекс
        // в батче: пропущенный при импорте сосед не меняет сторону колеса.
        let name = child.strip_prefix(parent)?.strip_prefix("_wheel_")?;
        let (side, rear) = match name {
            "left" => (1., false),
            "right" => (-1., false),
            "left_rear" if parent == "mortar" => (1., true),
            "right_rear" if parent == "mortar" => (-1., true),
            _ => return None,
        };
        let (radius, x, y) = match parent {
            "cannon" | "framegun" => (0.34, 0.68, 0.),
            "multicannon" => (0.34, 0.718, 0.),
            "howitzer" => (0.34, 0.6515, 0.),
            "mortar" => (0.078, 0.599, if rear { 0.93 } else { -0.93 }),
            _ => return None,
        };
        let offset = Vec3::from(client::vat::to_world([side * x, y, 2. * radius], scale));
        // Ветка без TLF (0x006261bc–0x0062621e) проецирует на луч
        // от ступицы к ТОЧКЕ родителя, а не на продольную ось.
        let target = Vec3::from(client::vat::to_world([0., 1., 0.], scale));
        Some(Self {
            offset,
            radians_per_tile: (target - offset).normalize_or_zero() / radius,
        })
    }

    pub(crate) fn attach(self, origin: Vec3, rotation: Quat) -> (Transform, Rolling) {
        // BehaviourCreate предшествует установке смещения (initial.inc:136–140).
        // Конструктор запоминает положение до посадки (0x00625f1c–0x00625f3b).
        let theta = self.offset.dot(self.radians_per_tile);
        let transform =
            Transform::from_translation(self.offset).with_rotation(Quat::from_rotation_x(theta));
        let state = Rolling {
            center: origin + rotation * self.offset,
            radians_per_tile: self.radians_per_tile,
        };
        (transform, state)
    }
}

#[derive(Component)]
pub(crate) struct Rolling {
    center: Vec3,
    radians_per_tile: Vec3,
}

/// Сразу после sync_units, до распространения Transform на цвет и тень.
/// Смещение ступицы включает и дугу при развороте корпуса на месте.
pub(crate) fn roll(
    roots: Query<&Transform, Without<Rolling>>,
    mut wheels: Query<(&ChildOf, &mut Transform, &mut Rolling)>,
) {
    for (parent, mut local, mut wheel) in &mut wheels {
        let Ok(root) = roots.get(parent.parent()) else {
            continue;
        };
        let center = root.translation + root.rotation * local.translation;
        if wheel.center == center {
            continue;
        }
        let theta = (center - wheel.center).dot(root.rotation * wheel.radians_per_tile);
        wheel.center = center;
        local.rotation = (local.rotation * Quat::from_rotation_x(theta)).normalize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mount(sid: &str, part: &str) -> Mount {
        let scale = if sid == "mortar" { 0.38 } else { 0.5 };
        Mount::for_part(sid, &format!("{sid}_wheel_{part}"), [scale; 3]).unwrap()
    }

    #[test]
    fn mounts_follow_child_name_and_parent_scale() {
        for (sid, x) in [
            ("cannon", 0.34),
            ("framegun", 0.34),
            ("multicannon", 0.359),
            ("howitzer", 0.32575),
        ] {
            for (side, sign) in [("left", -1.), ("right", 1.)] {
                let m = mount(sid, side);
                assert!(m.offset.abs_diff_eq(Vec3::new(sign * x, 0.34, 0.), 1e-5));
            }
        }
        let front = mount("mortar", "left");
        let back = mount("mortar", "right_rear");
        assert!(front
            .offset
            .abs_diff_eq(Vec3::new(-0.22762, 0.05928, -0.3534), 1e-5));
        assert!(back
            .offset
            .abs_diff_eq(Vec3::new(0.22762, 0.05928, 0.3534), 1e-5));
        assert!((front.radians_per_tile.z - 12.208).abs() < 0.001);
        assert!((back.radians_per_tile.z - 1.441).abs() < 0.001);
        for bad in ["mortar_wheel_left", "cannon_wheel_right_rear", "cannon"] {
            assert!(Mount::for_part("cannon", bad, [0.5; 3]).is_none());
        }
        assert!(Mount::for_part("cart", "cart_wheel_right", [1.; 3]).is_none());
    }

    #[test]
    fn straight_turn_and_stop_use_the_rendered_hub_path() {
        let mut app = App::new();
        app.add_systems(Update, roll);
        let root = app.world_mut().spawn(Transform::IDENTITY).id();
        let [left, right] = ["left", "right"].map(|side| {
            let pair = mount("cannon", side).attach(Vec3::ZERO, Quat::IDENTITY);
            app.world_mut().spawn((pair, ChildOf(root))).id()
        });
        let pose = |app: &App, id| app.world().get::<Transform>(id).unwrap().rotation;
        let initial = pose(&app, left);
        assert!(initial.abs_diff_eq(Quat::from_rotation_x(-56.2f32.to_radians()), 0.001));
        for i in 1..=10 {
            app.world_mut()
                .get_mut::<Transform>(root)
                .unwrap()
                .translation
                .z = -0.1 * i as f32;
            app.update();
        }
        let moved = pose(&app, left);
        assert!(moved.abs_diff_eq(initial * Quat::from_rotation_x(-2.120), 0.001));
        assert_eq!(moved, pose(&app, right));
        app.update();
        assert_eq!(moved, pose(&app, left));
        app.world_mut().get_mut::<Transform>(root).unwrap().rotation = Quat::from_rotation_y(0.01);
        app.update();
        let l = (moved.inverse() * pose(&app, left)).to_scaled_axis().x;
        let r = (moved.inverse() * pose(&app, right)).to_scaled_axis().x;
        assert!(l > 0.007 && r < -0.007 && (l + r).abs() < 0.0001);
    }

    #[test]
    fn imported_parts_bind_all_twelve_wheels() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        for sid in ["cannon", "framegun", "multicannon", "howitzer", "mortar"] {
            let parts = importer::load_unit_parts(&dir, sid).unwrap();
            let count = parts
                .iter()
                .filter_map(|p| Mount::for_part(sid, &p.model.sid, p.model.scale.xyz))
                .count();
            assert_eq!(count, if sid == "mortar" { 4 } else { 2 }, "{sid}");
        }
    }
}
