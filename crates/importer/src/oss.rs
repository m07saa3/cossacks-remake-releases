//! Парсер `.oss` — скелетные модели юнитов GSC (формат восстановлен по 335
//! файлам Steam-копии, все парсятся байт-в-байт без остатка).
//!
//! Раскладка (little-endian):
//! ```text
//! header, 24 байта: 6×i32 = num_frames, fps (везде 30), num_bones,
//!                   num_vertices, num_tris, num_st
//! positions: num_vertices × 3×f32          — бинд-поза
//! tri_v:     num_tris × 3×i32              — индексы вершин
//! uv:        num_st × 2×f32                — texcoords (бывает >1 — тайлинг)
//! tri_st:    num_tris × 3×i32              — индексы uv по углам
//! influences: на каждую вершину — i32 count, затем count × (i32 bone, f32 weight);
//!             веса в сумме дают 1 (максимум влияний в файлах игры — 5)
//! frames:    BONE-MAJOR: num_bones × num_frames × (3×f32 translation,
//!            4×f32 quaternion xyzw) — все кадры кости 0, затем кости 1, ...
//!            (не frame-major! оба варианта дают одинаковый размер файла;
//!            отличили по данным: временной ряд непрерывен вдоль второго индекса)
//! ```
//! Скиннинг: `p' = Σᵢ wᵢ · (rot(conj(qᵢ), p_bind) + tᵢ)` — трансформы кости
//! абсолютные (model-space), но кватернион хранится в СОПРЯЖЁННОЙ конвенции:
//! вращаем обратным. Подобрано численно (examples/skinprobe.rs): с conj(q)
//! среднее искажение рёбер меша 2–5% (норма линейного скиннинга), с прямым
//! q — 100%+ (конечности разлетаются). Кадр 0 — почти единичные трансформы.

use anyhow::{ensure, Result};

use crate::cursor::{count, Cursor};
use crate::Tri;

#[derive(Debug, Clone, Copy)]
pub struct BoneTransform {
    /// Смещение (tx, ty, tz).
    pub t: [f32; 3],
    /// Кватернион (x, y, z, w), единичный.
    pub q: [f32; 4],
}

#[derive(Debug, Clone)]
pub struct OssModel {
    pub num_frames: usize,
    pub fps: u32,
    pub num_bones: usize,
    pub bind_positions: Vec<[f32; 3]>,
    pub uv: Vec<[f32; 2]>,
    pub tris: Vec<Tri>,
    /// Влияния костей на каждую вершину: (индекс кости, вес).
    pub influences: Vec<Vec<(u32, f32)>>,
    /// frames[кадр][кость].
    pub frames: Vec<Vec<BoneTransform>>,
}

pub fn parse(bytes: &[u8]) -> Result<OssModel> {
    let mut c = Cursor::new(bytes);
    let num_frames = count(c.i32()?, "num_frames")?;
    let fps = count(c.i32()?, "fps")? as u32;
    let num_bones = count(c.i32()?, "num_bones")?;
    let num_vertices = count(c.i32()?, "num_vertices")?;
    let num_tris = count(c.i32()?, "num_tris")?;
    let num_st = count(c.i32()?, "num_st")?;

    let mut bind_positions = Vec::with_capacity(num_vertices);
    for _ in 0..num_vertices {
        bind_positions.push(c.vec3()?);
    }

    let mut tri_v = Vec::with_capacity(num_tris);
    for _ in 0..num_tris {
        let v = [c.u32()?, c.u32()?, c.u32()?];
        for &i in &v {
            ensure!(
                (i as usize) < num_vertices,
                "индекс вершины {i} вне диапазона"
            );
        }
        tri_v.push(v);
    }

    let mut uv = Vec::with_capacity(num_st);
    for _ in 0..num_st {
        uv.push([c.f32()?, c.f32()?]);
    }

    let mut tris = Vec::with_capacity(num_tris);
    for v in tri_v {
        let st = [c.u32()?, c.u32()?, c.u32()?];
        for &i in &st {
            ensure!((i as usize) < num_st, "индекс st {i} вне диапазона");
        }
        tris.push(Tri { v, st });
    }

    let mut influences = Vec::with_capacity(num_vertices);
    for vi in 0..num_vertices {
        let n = count(c.i32()?, "influence count")?;
        ensure!(
            (1..=num_bones).contains(&n),
            "вершина {vi}: {n} влияний при {num_bones} костях"
        );
        let mut list = Vec::with_capacity(n);
        let mut sum = 0.0f32;
        for _ in 0..n {
            let bone = c.u32()?;
            ensure!(
                (bone as usize) < num_bones,
                "индекс кости {bone} вне диапазона"
            );
            let w = c.f32()?;
            sum += w;
            list.push((bone, w));
        }
        ensure!(
            (sum - 1.0).abs() < 0.01,
            "вершина {vi}: сумма весов {sum} != 1"
        );
        influences.push(list);
    }

    // В файле — bone-major ([кость][кадр]); транспонируем в frames[кадр][кость].
    let identity = BoneTransform {
        t: [0.0; 3],
        q: [0.0, 0.0, 0.0, 1.0],
    };
    let mut frames = vec![vec![identity; num_bones]; num_frames];
    for bone in 0..num_bones {
        for frame in frames.iter_mut() {
            let t = c.vec3()?;
            let q = [c.f32()?, c.f32()?, c.f32()?, c.f32()?];
            frame[bone] = BoneTransform { t, q };
        }
    }
    ensure!(
        c.remaining() == 0,
        "после кадров осталось {} байт — раскладка не сошлась",
        c.remaining()
    );

    Ok(OssModel {
        num_frames,
        fps,
        num_bones,
        bind_positions,
        uv,
        tris,
        influences,
        frames,
    })
}

/// Поворот ОБРАТНЫМ кватернионом (x, y, z, w) — конвенция хранения .oss
/// (см. шапку файла).
fn rotate_inv(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    rotate_xyzw(-q[0], -q[1], -q[2], q[3], v)
}

fn rotate_xyzw(qx: f32, qy: f32, qz: f32, qw: f32, v: [f32; 3]) -> [f32; 3] {
    // t = 2 * cross(q.xyz, v); v' = v + qw * t + cross(q.xyz, t)
    let tx = 2.0 * (qy * v[2] - qz * v[1]);
    let ty = 2.0 * (qz * v[0] - qx * v[2]);
    let tz = 2.0 * (qx * v[1] - qy * v[0]);
    [
        v[0] + qw * tx + (qy * tz - qz * ty),
        v[1] + qw * ty + (qz * tx - qx * tz),
        v[2] + qw * tz + (qx * ty - qy * tx),
    ]
}

impl OssModel {
    /// Позиции вершин кадра `frame` (скиннинг бинд-позы трансформами костей).
    pub fn bake_frame(&self, frame: usize) -> Vec<[f32; 3]> {
        let bones = &self.frames[frame];
        self.bind_positions
            .iter()
            .zip(&self.influences)
            .map(|(p, inf)| {
                let mut acc = [0.0f32; 3];
                for &(bone, w) in inf {
                    let b = &bones[bone as usize];
                    let r = rotate_inv(b.q, *p);
                    acc[0] += w * (r[0] + b.t[0]);
                    acc[1] += w * (r[1] + b.t[1]);
                    acc[2] += w * (r[2] + b.t[2]);
                }
                acc
            })
            .collect()
    }

    /// Все кадры разом (вершинная анимация из скелетной).
    pub fn bake_all(&self) -> Vec<Vec<[f32; 3]>> {
        (0..self.num_frames).map(|f| self.bake_frame(f)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_i32(b: &mut Vec<u8>, v: i32) {
        b.extend_from_slice(&v.to_le_bytes());
    }
    fn put_f32(b: &mut Vec<u8>, v: f32) {
        b.extend_from_slice(&v.to_le_bytes());
    }

    /// Синтетика: 2 кадра, 2 кости, 2 вершины (у второй — два влияния),
    /// 1 треугольник, 2 st.
    fn synthetic() -> Vec<u8> {
        let mut b = Vec::new();
        for v in [2i32, 30, 2, 2, 1, 2] {
            put_i32(&mut b, v);
        }
        for p in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0]] {
            for x in p {
                put_f32(&mut b, x);
            }
        }
        for i in [0i32, 1, 0] {
            put_i32(&mut b, i); // tri_v
        }
        for stv in [[0.0f32, 0.0], [1.0, 1.0]] {
            put_f32(&mut b, stv[0]);
            put_f32(&mut b, stv[1]);
        }
        for i in [0i32, 1, 1] {
            put_i32(&mut b, i); // tri_st
        }
        // вершина 0: одна кость; вершина 1: две по 0.5
        put_i32(&mut b, 1);
        put_i32(&mut b, 0);
        put_f32(&mut b, 1.0);
        put_i32(&mut b, 2);
        put_i32(&mut b, 0);
        put_f32(&mut b, 0.5);
        put_i32(&mut b, 1);
        put_f32(&mut b, 0.5);
        // BONE-MAJOR: кость 0 — [кадр0 единичный, кадр1 сдвиг (1,2,3)],
        // затем кость 1 — [кадр0 единичный, кадр1 поворот на 180° вокруг Z]
        for v in [0.0f32, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0] {
            put_f32(&mut b, v);
        }
        for v in [1.0f32, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0] {
            put_f32(&mut b, v);
        }
        for v in [0.0f32, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0] {
            put_f32(&mut b, v);
        }
        // 90° вокруг Z в конвенции файла: применяется как обратный (−90°)
        let s = std::f32::consts::FRAC_1_SQRT_2;
        for v in [0.0f32, 0.0, 0.0, 0.0, 0.0, s, s] {
            put_f32(&mut b, v);
        }
        b
    }

    #[test]
    fn parses_and_bakes() {
        let m = parse(&synthetic()).unwrap();
        assert_eq!(m.num_frames, 2);
        assert_eq!(m.fps, 30);
        assert_eq!(m.num_bones, 2);
        assert_eq!(m.tris[0].v, [0, 1, 0]);
        assert_eq!(m.tris[0].st, [0, 1, 1]);
        assert_eq!(m.influences[1], vec![(0, 0.5), (1, 0.5)]);

        // кадр 0 = бинд-поза
        let f0 = m.bake_frame(0);
        assert_eq!(f0, m.bind_positions);

        // кадр 1: v0 → сдвиг кости 0; v1 → полусумма сдвига кости 0 и
        // ОБРАТНОГО поворота кости 1: (1,0,0) на −90° вокруг Z → (0,−1,0).
        let f1 = m.bake_frame(1);
        assert_eq!(f1[0], [1.0, 2.0, 3.0]);
        let expect = [0.5f32 * (1.0 + 1.0), 0.5 * (2.0 - 1.0), 0.5 * 3.0];
        for (a, e) in f1[1].iter().zip(expect) {
            assert!((a - e).abs() < 1e-6, "{f1:?} vs {expect:?}");
        }
    }

    #[test]
    fn rejects_trailing_garbage() {
        let mut b = synthetic();
        b.extend_from_slice(&[0u8; 4]);
        assert!(parse(&b).is_err());
    }

    #[test]
    fn rejects_bad_weights() {
        let mut b = synthetic();
        // вес единственного влияния вершины 0 → 5.0
        // смещение: 24 + 2*12 + 3*4 + 2*8 + 3*4 + 4 + 4 = 24+24+12+16+12+8 = 96
        b[96..100].copy_from_slice(&5.0f32.to_le_bytes());
        assert!(parse(&b).is_err());
    }
}
