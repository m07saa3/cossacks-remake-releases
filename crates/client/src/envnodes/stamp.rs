//! N-K137, N-C127. Матрица отдельного экземпляра из pattern.lib.

use super::{fallback_scale, ENV_YAW_OFFSET};
use bevy::prelude::{Quat, Transform, Vec3};
use data::patterns::{art_base, StampMatrix};
use importer::ObjectScale;

fn decode(v: [i64; 3]) -> [f32; 3] {
    v.map(|axis| sim::Fx::from_bits(axis).to_num::<f32>())
}

/// Финальный проход dogenerate.inc:1984–2026. Для положительных диапазонов
/// ранняя коррекция леса оставляет выброс за той же границей, поэтому
/// итоговый выбор половины диапазона от неё не зависит (N-C127 §3.2).
fn corrected(mut s: [f32; 3], base: &str, profile: &ObjectScale, u: f32) -> [f32; 3] {
    if base.contains("terrainmesh") || base.contains("stones") {
        return s;
    }
    let [x, _, z] = profile.xyz;
    if profile.random {
        let lo = x * profile.min_factor;
        let mid = x * ((profile.min_factor + profile.max_factor) / 2.);
        let hi = x * profile.max_factor;
        if (hi - lo).abs() > mid * 0.05 {
            if s[0] < lo {
                s = [(lo + (mid - lo) * u).max(s[0]); 3];
            } else if s[0] > hi {
                s = [(mid + (hi - mid) * u).min(s[0]); 3];
            }
        }
    }
    if z != x && x != 0. {
        s[2] *= z / x;
    }
    s
}

pub(super) fn place(
    origin: Vec3,
    art: u16,
    profile: &ObjectScale,
    hash: u64,
    matrix: Option<StampMatrix>,
) -> Transform {
    let mut tf = Transform::from_translation(origin);
    let Some(m) = matrix else {
        let yaw = (hash >> 20 & 0xffff) as f32 / 65535.0 * std::f32::consts::TAU;
        return tf
            .with_rotation(Quat::from_rotation_y(yaw))
            .with_scale(fallback_scale(profile, hash));
    };

    // Все 112 terrainmesh имеют вертикальную Direction, Up в плоскости XZ.
    // Для нестандартного наклона используем только азимут (N-K137 §7).
    let [dx, _, dz] = decode(m.up);
    if dx != 0. || dz != 0. {
        tf.rotation = Quat::from_rotation_y(client::logic::yaw_from_dir(dx, dz) + ENV_YAW_OFFSET);
    }
    // Порядок Random у оригинала неизвестен. Подставляем стабильное число
    // для выбросов, не расходуя RNG симуляции.
    let u = (hash >> 40 & 0xffff) as f32 / 65535.;
    let [sx, sy, sz] = corrected(decode(m.scaling), art_base(art).unwrap_or(""), profile, u);
    // parse_env_model уже запёк DefaultScale в вершины. В Bevy вверх идёт
    // модельный Z. Нулевая ось бейка остаётся нулевой при любом множителе.
    let [x, y, z] = profile.xyz;
    let ratio = |s: f32, d: f32| if d == 0. { 1. } else { s / d };
    tf.scale = Vec3::new(ratio(sx, x), ratio(sz, z), ratio(sy, y));
    tf
}

#[cfg(test)]
mod grass;

#[cfg(test)]
mod tests {
    use super::*;
    use data::patterns::{art_index, STAMP_DECOR, STAMP_WOOD};

    fn fixed(value: f32) -> i64 {
        sim::Fx::from_num(value).to_bits()
    }

    fn matrix(scale: [f32; 3], up: [f32; 3]) -> StampMatrix {
        StampMatrix {
            scaling: scale.map(fixed),
            up: up.map(fixed),
            direction: [0, fixed(1.), 0],
        }
    }

    #[test]
    fn correction_preserves_the_interval_and_strict_five_percent_cutoff() {
        let mut p = ObjectScale {
            xyz: [20.; 3],
            random: true,
            min_factor: 0.975,
            max_factor: 1.025,
        };
        let outside = [12., 7., 10.];
        assert_eq!(corrected(outside, "pine1", &p, 0.5), outside);
        p.min_factor = 0.8;
        p.max_factor = 1.2;
        for x in [16., 20., 24.] {
            let s = [x, 9., 8.];
            assert_eq!(corrected(s, "pine1", &p, 0.5), s);
        }
        assert_eq!(corrected(outside, "pine1", &p, 0.5), [18.; 3]);
        assert_eq!(corrected([25.; 3], "pine1", &p, 0.5), [22.; 3]);
        p.random = false;
        p.xyz[2] = 15.;
        assert_eq!(corrected(outside, "pine1", &p, 0.5), [12., 7., 7.5]);
        p.random = true;
        for base in ["terrainmeshdesert1", "stonesdesert10"] {
            assert_eq!(corrected(outside, base, &p, 0.5), outside);
        }
    }

    #[test]
    fn absolute_axes_replace_baked_scale_and_keep_position() {
        let mut p = ObjectScale {
            xyz: [0.5, 0.25, 2.],
            ..Default::default()
        };
        let pos = Vec3::new(9., 3., 17.);
        let art = art_index("terrainmesh4");
        let m = matrix([2., 3., 4.], [1., 0., 0.]);
        let a = place(pos, art, &p, 0, Some(m));
        assert_eq!(a, place(pos, art, &p, u64::MAX, Some(m)));
        assert_eq!(a.translation, pos);
        let v = Vec3::from(client::vat::to_world([1.; 3], p.xyz));
        assert_eq!(v * a.scale, Vec3::new(-2., 4., 3.));
        assert!((a.rotation * Vec3::Z - Vec3::X).length() < 1e-6);
        let missing = place(pos, art, &p, 0, None);
        assert_eq!(missing, Transform::from_translation(pos));
        p.xyz = [0.; 3];
        assert!(place(pos, art, &p, 0, Some(m)).scale.is_finite());
    }

    #[test]
    fn plantain_height_is_applied_once() {
        let p = ObjectScale {
            xyz: [0.384, 0.384, 0.288],
            random: true,
            min_factor: 0.925,
            max_factor: 1.075,
        };
        // plantain.3 в plt1, pattern.lib:1986–2009.
        let s = corrected([0.5; 3], "plantain.3", &p, 0.5);
        assert!((Vec3::from(s) - Vec3::new(0.3984, 0.3984, 0.2988)).length() < 1e-6);
        let m = matrix([0.5; 3], [1., 0., 0.]);
        let tf = place(
            Vec3::ZERO,
            art_index("plantain.3"),
            &p,
            32768 << 40,
            Some(m),
        );
        assert!(
            (tf.scale * Vec3::new(0.384, 0.288, 0.384) - Vec3::new(0.3984, 0.2988, 0.3984))
                .length()
                < 1e-6
        );
    }

    #[test]
    fn stamped_mountains_match_independent_import_after_snapshot() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let db = spec_extractor::patternlib::read(&dir).unwrap();
        let names: Vec<_> = db
            .stamps
            .iter()
            .filter(|stamp| {
                stamp.name.starts_with("g_mnt_") || stamp.name.starts_with("desert_mnt_")
            })
            .map(|stamp| stamp.name.as_str())
            .collect();
        let originals = importer::pattern::load_patterns(&dir, &names).unwrap();
        let mut counts = [0; 2];
        for original in originals {
            let stamp = db.stamps.iter().find(|s| s.name == original.name).unwrap();
            let mut world = sim::World::new(1, sim::Map::open(128, 128), Vec::new());
            let mut expected = Vec::new();
            for o in &original.objects {
                if !o.base.starts_with("terrainmesh") {
                    continue;
                }
                let rec = stamp
                    .objects
                    .iter()
                    .find(|s| {
                        s.art == art_index(&o.base)
                            && (s.x as f32 / 1000. - o.pos[0]).abs() < 0.0011
                            && (s.z as f32 / 1000. - o.pos[2]).abs() < 0.0011
                    })
                    .expect("точная запись породы в штампе");
                let pos = sim::V2 {
                    x: sim::Fx::from_num(64. + o.pos[0]),
                    y: sim::Fx::from_num(64. + o.pos[2]),
                };
                let id = match rec.kind {
                    STAMP_DECOR => {
                        counts[0] += 1;
                        world.decor.push(sim::decor::DecorObject {
                            art: rec.art,
                            pos,
                            matrix: rec.matrix,
                        });
                        None
                    }
                    STAMP_WOOD => {
                        counts[1] += 1;
                        let id = world.spawn_resource_node(sim::economy::RES_WOOD, pos, 100);
                        let node = &mut world.nodes[id.index as usize];
                        node.art = rec.art;
                        node.matrix = rec.matrix;
                        Some(id)
                    }
                    kind => panic!("группа {kind}"),
                };
                expected.push((o, id));
            }
            let snapshot = sim::snapshot::save(&world).unwrap();
            let restored = sim::snapshot::load(&snapshot).unwrap();
            let mut decor = restored.decor.iter();
            for (o, id) in expected {
                let (art, m) = if let Some(id) = id {
                    let n = restored.node(id).unwrap();
                    (n.art, n.matrix)
                } else {
                    let d = decor.next().unwrap();
                    (d.art, d.matrix)
                };
                let profile = importer::default_scale(&dir, importer::RACE_ENV, &o.sid);
                let tf = place(Vec3::ZERO, art, &profile, 0, m);
                assert_eq!(tf, place(Vec3::ZERO, art, &profile, u64::MAX, m));
                assert!((tf.scale * 0.5 - Vec3::splat(o.scale)).length() < 1e-5);
                let expected_axis = Vec3::new(o.yaw.cos(), 0., o.yaw.sin());
                assert!((tf.rotation * Vec3::Z - expected_axis).length() < 1e-5);
            }
        }
        assert_eq!(counts, [22, 23]);
    }
}
