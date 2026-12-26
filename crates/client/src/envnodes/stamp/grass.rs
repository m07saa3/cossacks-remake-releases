//! N-K132. Проверяем отдельно весь каталог и подмножество генератора.

use super::place;
use bevy::prelude::Vec3;
use data::patterns::{
    art_base, art_index, art_prop, StampMatrix, StampObject, STAMP_DECOR, STAMP_WOOD,
};
use sim::{economy::RES_WOOD, Fx, V2};
use spec_extractor::patternlib;
use std::collections::BTreeMap;
use std::path::PathBuf;

const ONE: i64 = Fx::ONE.to_bits();
const STANDARD: [i64; 3] = [ONE, 0, 0];

// Явно запрошенная сверка не должна молча пропускаться на неверном пути.
fn game_dir() -> Option<PathBuf> {
    match std::env::var_os("COSSACKS3_DIR") {
        Some(dir) => Some(importer::find_game_dir(Some(dir.as_ref())).unwrap()),
        None => importer::find_game_dir(None).ok(),
    }
}

// Читаем векторы по полям из одной записи, независимо от автомата parse_lib.
// pattern.lib:13550–13573 — grasschamomile с поворотом.
fn vector(record: &str, field: &str) -> [f64; 3] {
    let mut lines = record.split_once(field).unwrap().1.lines().skip(1);
    ["X", "Y", "Z"].map(|axis| {
        let (key, value) = lines.next().unwrap().trim().split_once(" = ").unwrap();
        assert_eq!(key, axis);
        value.parse().unwrap()
    })
}

fn source_grass(raw: &str) -> BTreeMap<&str, Vec<StampObject>> {
    let mut result = BTreeMap::new();
    for section in raw
        .split("section.begin")
        .filter(|s| s.contains("BaseName = grass"))
    {
        let name = section
            .trim_start()
            .lines()
            .next()
            .unwrap()
            .strip_prefix("Name = ")
            .unwrap()
            .trim();
        let header = section.split_once("Objects : struct.begin").unwrap().0;
        assert!(header.lines().any(|l| l.trim() == "ObjectsScale = 1"));
        let mut objects = vec![];
        for block in section
            .split("BaseName = ")
            .filter(|b| b.starts_with("grass"))
        {
            let base = block.lines().next().unwrap().trim();
            let [x, _, z] = vector(block, "Position :");
            let bits = |v: f64| (v * ONE as f64).round() as i64;
            let matrix = StampMatrix {
                direction: vector(block, "Direction :").map(bits),
                up: vector(block, "Up :").map(bits),
                scaling: vector(block, "Scaling :").map(bits),
            };
            assert_eq!(matrix.direction, [0, ONE, 0]);
            assert_eq!(matrix.up[1], 0);
            objects.push(StampObject {
                kind: if base.starts_with("grassdesert") {
                    STAMP_WOOD
                } else {
                    STAMP_DECOR
                },
                art: art_index(base),
                x: (x * 1000.) as i32,
                z: (z * 1000.) as i32,
                matrix: Some(matrix),
            });
        }
        assert!(result.insert(name, objects).is_none());
    }
    result
}

#[test]
fn all_grass_matrices_include_rotated_instances_outside_generator() {
    let Some(dir) = game_dir() else {
        return;
    };
    let bytes = std::fs::read(dir.join("data/pattern/pattern.lib")).unwrap();
    let raw = String::from_utf8_lossy(&bytes);
    let source = source_grass(&raw);
    let names = source.keys().map(|s| s.to_string()).collect();
    let stamps = patternlib::parse_lib(&raw, &names);
    let mut total = 0;
    let mut rotated = 0;
    for (name, expected) in source {
        let mut records = stamps[name].objects.iter();
        for object in expected {
            // У трёх пустынных пород вне выборки нет индекса в ENV_ART.
            let actual = records.find(|s| (s.art, s.x, s.z) == (object.art, object.x, object.z));
            assert_eq!(actual, Some(&object), "{name}");
            total += 1;
            rotated += usize::from(object.matrix.unwrap().up != STANDARD);
        }
    }
    assert_eq!((total, rotated), (2972, 15));
}

#[test]
fn selected_grass_keeps_its_matrix_in_both_snapshot_branches() {
    let Some(dir) = game_dir() else {
        return;
    };
    let bytes = std::fs::read(dir.join("data/pattern/pattern.lib")).unwrap();
    let raw = String::from_utf8_lossy(&bytes);
    let source = source_grass(&raw);
    let db = patternlib::read(&dir).unwrap();
    // pattern.lib:404212 и :711296. Два поворота остаются вне выборки.
    for name in ["i_mnt_big_3", "k_plain_mid_13"] {
        assert!(source[name]
            .iter()
            .any(|o| o.matrix.unwrap().up != STANDARD));
        assert!(db.stamps.iter().all(|stamp| stamp.name != name));
    }
    let mut world = sim::World::new(1, sim::Map::open(128, 128), vec![]);
    let mut expected = Vec::new();
    for stamp in &db.stamps {
        let mut records = stamp
            .objects
            .iter()
            .filter(|o| art_base(o.art).is_some_and(|b| b.starts_with("grass")));
        for original in source.get(stamp.name.as_str()).into_iter().flatten() {
            let rec = records.next().unwrap();
            assert_eq!(rec, original, "{}", stamp.name);
            let axis = |n: i32| Fx::from_num(64.5 + f64::from(n) / 1000.);
            let pos = V2::new(axis(rec.x), axis(rec.z));
            match rec.kind {
                STAMP_DECOR => world.decor.push(sim::decor::DecorObject {
                    art: rec.art,
                    pos,
                    matrix: rec.matrix,
                }),
                STAMP_WOOD => {
                    let id = world.spawn_resource_node(RES_WOOD, pos, 100);
                    let n = &mut world.nodes[id.index as usize];
                    n.art = rec.art;
                    n.matrix = rec.matrix;
                }
                kind => panic!("группа {kind}"),
            }
            expected.push(original);
        }
        assert!(records.next().is_none());
    }
    let restored = sim::snapshot::load(&sim::snapshot::save(&world).unwrap()).unwrap();
    let decor = client::logic::view_decor(&restored);
    let nodes = client::logic::view_nodes(&restored);
    assert_eq!((decor.len(), nodes.len()), (1257, 126));
    let mut decor = decor.iter().enumerate();
    let mut nodes = nodes.iter();
    let mut profiles = BTreeMap::new();
    let (mut rotated, mut adjusted) = (0, 0);
    for original in expected {
        let (art, matrix, sid) = if original.kind == STAMP_DECOR {
            let (i, d) = decor.next().unwrap();
            (d.art, restored.decor[i].matrix, art_prop(d.art))
        } else {
            let n = nodes.next().unwrap();
            (
                n.art,
                restored.node(n.id).unwrap().matrix,
                super::super::env_sid(n.kind, n.art),
            )
        };
        assert_eq!((art, matrix), (original.art, original.matrix));
        let profile = profiles
            .entry(art)
            .or_insert_with(|| importer::default_scale(&dir, importer::RACE_ENV, sid.unwrap()));
        let m = original.matrix.unwrap();
        rotated += usize::from(m.up != STANDARD);
        let up = Vec3::from(m.up.map(|v| Fx::from_bits(v).to_num::<f32>())).normalize();
        let first = place(Vec3::ZERO, art, profile, 0, matrix);
        let last = place(Vec3::ZERO, art, profile, u64::MAX, matrix);
        assert_eq!(first.rotation, last.rotation);
        assert!((first.rotation * Vec3::Z - up).length() < 1e-5);
        let s = Fx::from_bits(m.scaling[0]).to_num::<f32>();
        let d = profile.xyz[0];
        assert_eq!(m.scaling, [m.scaling[0]; 3]);
        assert_eq!(profile.xyz, [d; 3]);
        let range = d * profile.min_factor..=d * profile.max_factor;
        if profile.random && !range.contains(&s) {
            adjusted += 1;
            for tf in [first, last] {
                assert_eq!(tf.scale, Vec3::splat(tf.scale.x));
                assert!(range.contains(&(tf.scale.x * d)));
            }
        } else {
            assert_eq!(first.scale, last.scale);
            assert_eq!(first.scale, Vec3::splat(s / d));
        }
    }
    assert_eq!((rotated, adjusted), (13, 107));
}
