//! Численный подбор семантики трансформов кости .oss: правильная формула
//! скиннинга сохраняет длины рёбер меша (искажение — только у суставов).
//! Считаем среднее относительное искажение рёбер для кандидатов формул.
//!
//! `cargo run -p importer --example skinprobe [sid]`

use importer::oss::{parse, OssModel};
use std::path::Path;

fn rot(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let [qx, qy, qz, qw] = q;
    let tx = 2.0 * (qy * v[2] - qz * v[1]);
    let ty = 2.0 * (qz * v[0] - qx * v[2]);
    let tz = 2.0 * (qx * v[1] - qy * v[0]);
    [
        v[0] + qw * tx + (qy * tz - qz * ty),
        v[1] + qw * ty + (qz * tx - qx * tz),
        v[2] + qw * tz + (qx * ty - qy * tx),
    ]
}

fn conj(q: [f32; 4]) -> [f32; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

type Formula = fn([f32; 4], [f32; 3], [f32; 3]) -> [f32; 3];

fn bake(m: &OssModel, frame: usize, f: Formula) -> Vec<[f32; 3]> {
    let bones = &m.frames[frame];
    m.bind_positions
        .iter()
        .zip(&m.influences)
        .map(|(p, inf)| {
            let mut acc = [0.0f32; 3];
            for &(bone, w) in inf {
                let b = &bones[bone as usize];
                let r = f(b.q, b.t, *p);
                acc[0] += w * r[0];
                acc[1] += w * r[1];
                acc[2] += w * r[2];
            }
            acc
        })
        .collect()
}

fn edge_distortion(m: &OssModel, baked: &[[f32; 3]]) -> f32 {
    let mut sum = 0.0f32;
    let mut n = 0usize;
    let dist = |a: [f32; 3], b: [f32; 3]| {
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    };
    for t in &m.tris {
        for (i, j) in [(0, 1), (1, 2), (2, 0)] {
            let (a, b) = (t.v[i] as usize, t.v[j] as usize);
            let l0 = dist(m.bind_positions[a], m.bind_positions[b]);
            if l0 > 1e-4 {
                sum += (dist(baked[a], baked[b]) - l0).abs() / l0;
                n += 1;
            }
        }
    }
    sum / n as f32
}

fn main() -> anyhow::Result<()> {
    let sid = std::env::args().nth(1).unwrap_or_else(|| "pikeman".into());
    let game = importer::find_game_dir(None)?;
    let path = game
        .join("data")
        .join("actors")
        .join("units")
        .join(format!("{sid}.oss"));
    let m = parse(&std::fs::read(Path::new(&path))?)?;

    let candidates: [(&str, Formula); 4] = [
        ("A: R*p + t      ", |q, t, p| {
            let r = rot(q, p);
            [r[0] + t[0], r[1] + t[1], r[2] + t[2]]
        }),
        ("B: R*(p + t)    ", |q, t, p| {
            rot(q, [p[0] + t[0], p[1] + t[1], p[2] + t[2]])
        }),
        ("C: R^-1*p + t   ", |q, t, p| {
            let r = rot(conj(q), p);
            [r[0] + t[0], r[1] + t[1], r[2] + t[2]]
        }),
        ("D: R^-1*(p + t) ", |q, t, p| {
            rot(conj(q), [p[0] + t[0], p[1] + t[1], p[2] + t[2]])
        }),
    ];

    println!("{sid}: среднее искажение рёбер по кадрам (меньше = правильнее)");
    println!("формула          |  кадр 0 |  кадр 6 | кадр 12 | кадр 18 | кадр 40");
    for (name, f) in candidates {
        let mut row = name.to_string();
        for frame in [0usize, 6, 12, 18, 40] {
            let baked = bake(&m, frame, f);
            row.push_str(&format!(" | {:7.4}", edge_distortion(&m, &baked)));
        }
        println!("{row}");
    }
    Ok(())
}
