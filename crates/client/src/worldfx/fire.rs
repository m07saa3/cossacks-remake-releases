//! Авторская графика очага. Время и размеры слоёв — M4-match-fx §1,4.
//! Форма, движение и интерполяция цветов — приближение для процедурных текстур.
use super::{smoke_anchor, SmokePoint, BUCKETS};
use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use std::{f32::consts::TAU, time::Duration};

/// 0..127 — старт, 128..255 — петля. Считаем от рождения точки,
/// чтобы при гашении и новом розжиге не наследовать старый кадр.
pub(super) fn frame(age: Duration) -> u8 {
    let step = age.as_millis() / 14;
    if step < 128 {
        step as u8
    } else {
        128 + (step % 128) as u8
    }
}

pub(super) fn buckets(frame: u8) -> (u8, u8) {
    if frame < 128 {
        return (0, 0);
    }
    let t = (frame - 128) as f32 / 128.;
    let pulse = 1. - (2. * t - 1.).abs();
    (
        (pulse * BUCKETS as f32).round() as u8,
        (t * BUCKETS as f32).round() as u8,
    )
}

pub(super) fn transforms(
    origin: Vec3,
    point: SmokePoint,
    view: Quat,
    mirror: bool,
    frame: u8,
) -> [Transform; 2] {
    let start = frame < 128;
    let t = (frame % 128) as f32 / 128.;
    let phase = t * TAU;
    let anchor = smoke_anchor(origin, point);
    let normal = Vec3::from_array(point.normal).normalize_or_zero();
    let sign = if mirror { -1. } else { 1. };
    let growth = if start {
        0.18 + 0.82 * (t * 3.).min(1.)
    } else {
        1.
    };
    let flicker = 0.92 + 0.08 * (phase * 5.).sin() + 0.06 * (phase * 9.).cos();
    let height = 256. / 110. * growth * flicker;
    let fire = Transform {
        translation: anchor + Vec3::Y * (0.38 * height) + normal * 0.08,
        rotation: view * Quat::from_rotation_z(sign * 0.08 * (phase * 4.).sin()),
        scale: Vec3::new(sign * 128. / 110. * growth, height, 1.),
    };
    let smoke_scale = if start { growth / 138. } else { 0.8 / 110. };
    let tilt = if start { -3. } else { -3. + 6. * t };
    let smoke = Transform {
        translation: anchor + Vec3::Y * (growth * (1.2 + 0.75 * t)) + normal * (0.15 + 0.25 * t),
        rotation: view * Quat::from_rotation_z(tilt.to_radians()),
        scale: Vec3::new(sign * 128. * smoke_scale, 256. * smoke_scale, 1.),
    };
    [fire, smoke]
}

pub(super) fn textures(images: &mut Assets<Image>) -> [Handle<Image>; 2] {
    const W: u32 = 64;
    const H: u32 = 128;
    [true, false].map(|flame| {
        let mut pixels = Vec::with_capacity((W * H * 4) as usize);
        for row in 0..H {
            let y = 1. - (row as f32 + 0.5) / H as f32;
            for col in 0..W {
                let x = (col as f32 + 0.5) * 2. / W as f32 - 1.;
                let wave = (13. * y + x * 4.).sin() + (23. * y - 8. * x).cos();
                let (rgb, alpha) = if flame {
                    let bend = 0.13 * (y * 9.).sin() + 0.05 * wave;
                    let edge = (1. - y) * (0.52 + 0.13 * (x * 15. + y * 7.).sin());
                    let core = (1. - (x - bend).abs() / edge).clamp(0., 1.);
                    let heat = (core * (1. - y)).sqrt();
                    (
                        [255, (100. + 155. * heat) as u8, (30. + 225. * heat) as u8],
                        core.sqrt() * (y * 5.).min(1.) * (1. - y * y),
                    )
                } else {
                    let radius = (x * x + (2. * y - 1.).powi(2)).sqrt();
                    let density = (1. - radius + 0.12 * wave).clamp(0., 1.);
                    ([255; 3], density.sqrt() * (1. - radius).clamp(0., 1.) * 1.3)
                };
                pixels.extend(rgb);
                pixels.push((alpha * 255.) as u8);
            }
        }
        images.add(Image::new(
            Extent3d {
                width: W,
                height: H,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            pixels,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        ))
    })
}

#[test]
fn independent_births_and_loop_boundary() {
    let frame_at = |ms| frame(Duration::from_millis(ms));
    assert_eq!(frame_at(1778), 127);
    assert_eq!(frame_at(1791), 127);
    assert_eq!(frame_at(1792), 128);
    assert_eq!(frame_at(1792 - 500), 92);
    assert_eq!(frame_at(3583), 255);
    assert_eq!(frame_at(3584), 128);
    assert_eq!(frame_at(0), 0);
    assert_eq!(buckets(127), (0, 0));
    assert_eq!(buckets(192), (BUCKETS, BUCKETS / 2));
}
