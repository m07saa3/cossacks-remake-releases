//! Авторская графика очага. Время и размеры слоёв — M4-match-fx §1,4.
//! Форма, движение и интерполяция цветов — приближение для процедурных текстур.
use super::{smoke_anchor, SmokePoint};
use bevy::{
    asset::RenderAssetUsages,
    math::Affine2,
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

// Положение меняется каждые 14 мс. Один рисунок на восемь шагов
// ограничивает объём общей текстуры и число переключений материалов.
const MASKS: u8 = 16;
const WIDTH: u32 = 48;
const HEIGHT: u32 = 96;

pub(super) fn material_index(frame: u8) -> u8 {
    frame / (128 / MASKS)
}

fn material(images: &[Handle<Image>; 2], index: u8, flame: bool) -> StandardMaterial {
    let mask = index % MASKS;
    let t = mask as f32 / MASKS as f32;
    let pulse = if index < MASKS {
        0.
    } else {
        1. - (2. * t - 1.).abs()
    };
    let (color, mode, image) = if flame {
        (
            Color::linear_rgba(3.5, 2.3, 1.1, 0.5 + 0.2 * pulse),
            AlphaMode::Add,
            &images[0],
        )
    } else {
        let shade = 1. - 0.22 * pulse;
        (
            Color::srgb(shade, shade, shade).with_alpha(0.75 + 0.15 * pulse),
            AlphaMode::Blend,
            &images[1],
        )
    };
    StandardMaterial {
        base_color: color,
        base_color_texture: Some(image.clone()),
        uv_transform: Affine2::from_scale_angle_translation(
            Vec2::new(1., 1. / MASKS as f32),
            0.,
            Vec2::new(0., t),
        ),
        unlit: true,
        alpha_mode: mode,
        cull_mode: None,
        ..default()
    }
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
    // Движение вверх заложено в масках. Сам носитель качается около
    // опоры, чтобы при смене фазы весь столб дыма не падал вниз.
    let tilt = if start { -3. } else { -3. * phase.cos() };
    let smoke = Transform {
        translation: anchor + Vec3::Y * (growth * (1.06 + 0.07 * phase.sin())) + normal * 0.18,
        rotation: view * Quat::from_rotation_z(tilt.to_radians()),
        scale: Vec3::new(sign * 128. * smoke_scale, 256. * smoke_scale, 1.),
    };
    [fire, smoke]
}

// У основания языки сливаются. Выше расходятся и гаснут на разной высоте.
fn flame(x: f32, y: f32, phase: f32) -> [u8; 4] {
    let h = (y - 0.12) / 0.16;
    let bend = 0.12 * h * (5. * h - 3. * phase).sin();
    let x = x - bend;
    let tip = 0.87 + 0.14 * (2. * phase).cos();
    let center = 1. - (x.abs() * 2.8 + h / tip);
    let side = 0.81 - ((x - 0.40 * h).abs() * 3.8 + h) + 0.16 * (4. * phase).sin();
    let other = 0.75 - ((x + 0.47 * h).abs() * 3.5 + h) + 0.15 * (3. * phase).cos();
    let heat = center.max(side).max(other) + 0.09 * (13. * x + 9. * h - 4. * phase).sin();
    let core = (heat * 1.95).clamp(0., 1.);
    let glow = (0.58 + heat).clamp(0., 1.);
    let base = ((y - 0.035) * 13.).clamp(0., 1.);
    let alpha = (0.6 * core + 0.4 * glow) * base;
    [
        255,
        (85. + 170. * core) as u8,
        (16. + 239. * core) as u8,
        (255. * alpha) as u8,
    ]
}

// Сглаженный шум с периодом по вертикали. Строки за верхним краем
// повторяются снизу, поэтому за цикл поле можно сдвинуть на весь период.
fn noise(x: f32, y: f32, period: i32) -> f32 {
    fn sample(x: i32, y: i32) -> f32 {
        let mut seed = (x as u32).wrapping_mul(0x9e37_79b9) ^ (y as u32).wrapping_mul(0x85eb_ca6b);
        seed ^= seed >> 16;
        seed = seed.wrapping_mul(0x7feb_352d);
        seed ^= seed >> 15;
        (seed >> 16) as f32 / 32768. - 1.
    }
    let smooth = |t: f32| t * t * (3. - 2. * t);
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let u = smooth(x - ix as f32);
    let v = smooth(y - iy as f32);
    let row = |j: i32| {
        let j = j.rem_euclid(period);
        let a = sample(ix, j);
        a + u * (sample(ix + 1, j) - a)
    };
    let a = row(iy);
    a + v * (row(iy + 1) - a)
}

// Крупные клубы, завихрения и мелкие неоднородности движутся с разной
// скоростью. Крупный слой отклоняет более мелкие в стороны.
fn smoke(x: f32, y: f32, phase: f32) -> [u8; 4] {
    let t = phase / TAU;
    let billow = noise(2.4 * x + 8.2, 6. * y - 3. * t, 3);
    let x = x - 0.16 * billow;
    let curl = noise(5.3 * x - 6.7, 13. * y - 5. * t + 0.8 * billow, 5);
    let detail = noise(12. * x + 0.8 * curl, 27. * y - 7. * t + 0.6 * billow, 7);
    let density = 0.19 * billow + 0.12 * curl + 0.07 * detail;
    let radius = (x * x + (2. * y - 1.).powi(2)).sqrt();
    let edge = (y.min(1. - y) * 12.).min(1.);
    let alpha = (3. * (1.1 - radius + density)).clamp(0., 1.) * edge;
    let gray = (103. + 112. * density + 20. * detail) as u8;
    [gray, gray, gray, (alpha * 255.) as u8]
}

fn pixels(draw: fn(f32, f32, f32) -> [u8; 4]) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((WIDTH * HEIGHT * MASKS as u32 * 4) as usize);
    for mask in 0..MASKS {
        let phase = TAU * mask as f32 / MASKS as f32;
        for row in 0..HEIGHT {
            let y = 1. - (row as f32 + 0.5) / HEIGHT as f32;
            for col in 0..WIDTH {
                let x = (col as f32 + 0.5) * 2. / WIDTH as f32 - 1.;
                let mut pixel = draw(x, y, phase);
                // Граница между соседними масками при линейной фильтрации.
                if row == 0 || row == HEIGHT - 1 || col == 0 || col == WIDTH - 1 {
                    pixel[3] = 0;
                }
                pixels.extend(pixel);
            }
        }
    }
    pixels
}

pub(super) fn materials(
    images: &mut Assets<Image>,
    materials: &mut Assets<StandardMaterial>,
) -> Vec<[Handle<StandardMaterial>; 2]> {
    let textures = [flame as fn(_, _, _) -> _, smoke].map(|draw| {
        images.add(Image::new(
            Extent3d {
                width: WIDTH,
                height: HEIGHT * MASKS as u32,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            pixels(draw),
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        ))
    });
    // Каждой фазе соответствует общая пара материалов. При смене кадра
    // достаточно заменить две ссылки без поиска в хеш-таблице.
    (0..2 * MASKS)
        .map(|index| [true, false].map(|flame| materials.add(material(&textures, index, flame))))
        .collect()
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
    assert_eq!(material_index(127), MASKS - 1);
    assert_eq!(material_index(128), MASKS);
    assert_eq!(material_index(255), 2 * MASKS - 1);
}

#[test]
fn moving_masks_and_stable_smoke_at_both_seams() {
    let point = SmokePoint {
        x: 0.,
        y: 0.,
        height: 1.,
        normal: [0., 0., 1.],
    };
    let cloud = |frame| transforms(Vec3::ZERO, point, Quat::IDENTITY, false, frame)[1];
    for before in [127, 255] {
        let a = cloud(before);
        let b = cloud(128);
        assert!(a.translation.distance(b.translation) < 0.01);
        assert!(a.scale.distance(b.scale) < 0.02);
        assert!(a.rotation.angle_between(b.rotation) < 0.01);
    }
    let size = (WIDTH * HEIGHT * 4) as usize;
    for strip in [pixels(flame), pixels(smoke)] {
        let masks = strip.chunks_exact(size).collect::<Vec<_>>();
        assert_eq!(masks.len(), MASKS as usize);
        for i in 0..masks.len() {
            let next = (i + 1) % masks.len();
            let change = masks[i]
                .iter()
                .zip(masks[next])
                .skip(3)
                .step_by(4)
                .map(|(a, b)| a.abs_diff(*b) as usize)
                .sum::<usize>();
            assert!(change > 0);
            assert!(change < size * 12);
        }
    }
}
