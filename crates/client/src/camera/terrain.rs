//! N-C129. Один отрезок от глаза до поверхности рельефа для клика, курсора и приказа.
use crate::render::water::HeightField;
use bevy::{math::DVec3, prelude::*};
use client::logic::{pick::Ray, BuildingView, UnitView};
use std::sync::Arc;

#[cfg(test)]
mod tests;

/// Лёгкий индекс сцены на матч. Высоты разделены с ReliefRes и загрузчиком земли.
#[derive(Default)]
pub(crate) struct Terrain {
    field: Option<Arc<HeightField>>,
    range: (f32, f32),
}

impl Terrain {
    pub fn new(hf: Arc<HeightField>, range: (f32, f32)) -> Self {
        Self {
            field: Some(hf),
            range,
        }
    }

    pub fn height(&self, x: f32, z: f32) -> f32 {
        self.field.as_ref().map_or(0., |h| h.at(x, z))
    }

    /// Та же опора, что у моделей. Смещение всегда локальное.
    pub fn anchor(&self, x: f32, z: f32, offset: f32) -> Vec3 {
        Vec3::new(x, self.height(x, z) + offset, z)
    }

    /// Вызывать только для заново собранных коробок в локальных координатах.
    pub fn raise_boxes(&self, units: &mut [UnitView]) {
        if self.range != (0., 0.) {
            for u in units {
                let y = u.naval.surface().unwrap_or_else(|| self.height(u.x, u.y));
                u.pick_box.min.1 += y;
                u.pick_box.max.1 += y;
            }
        }
    }

    /// Поднять вновь собранные локальные коробки зданий и ворот вместе с корпусами.
    pub fn raise_building_pick_boxes(&self, buildings: &mut [BuildingView]) {
        if self.range != (0., 0.) {
            for b in buildings {
                if let Some(bounds) = &mut b.pick_box {
                    bounds.raise(self.height(b.x, b.y));
                }
                if let Some(bounds) = &mut b.gate_pick_box {
                    bounds.raise(self.height(b.x, b.y));
                }
            }
        }
    }

    pub fn cursor(&self, camera: &Camera, tf: &GlobalTransform, at: Vec2) -> Option<(f32, f32)> {
        let ray = self.ray(camera, tf, at)?;
        Some((ray.ground.0, ray.ground.2))
    }

    /// И превью, и нажатие относят дальнюю кромку к последнему тайлу.
    pub fn wall_cursor(
        &self,
        camera: &Camera,
        tf: &GlobalTransform,
        at: Vec2,
        size: (f32, f32),
    ) -> Option<(f32, f32)> {
        let (x, z) = self.cursor(camera, tf, at)?;
        Some(if size.0 > 0. && size.1 > 0. {
            (x.clamp(0., size.0 - 0.001), z.clamp(0., size.1 - 0.001))
        } else {
            (x, z)
        })
    }

    pub fn ray(&self, camera: &Camera, tf: &GlobalTransform, at: Vec2) -> Option<Ray> {
        let ray = camera.viewport_to_world(tf, at).ok()?;
        let p = self.hit(ray.origin, *ray.direction)?;
        Some(Ray {
            eye: tf.translation().into(),
            ground: p.into(),
        })
    }

    fn hit(&self, origin: Vec3, direction: Vec3) -> Option<Vec3> {
        if !origin.is_finite() || !direction.is_finite() || direction.y >= -1e-6 {
            return None;
        }
        // До загрузки карты и на нулевой плоскости сохраняем прежнюю арифметику f32.
        if self.range == (0., 0.) {
            let t = -origin.y / direction.y;
            let p = origin + direction * t;
            return (t >= 0.
                && p.is_finite()
                && self.field.as_ref().is_none_or(|h| {
                    (0.0..=h.w as f32).contains(&p.x) && (0.0..=h.h as f32).contains(&p.z)
                }))
            .then_some(p);
        }
        let hf = self.field.as_ref()?;
        if hf.w == 0 || hf.h == 0 {
            return None;
        }
        let o = origin.as_dvec3();
        let d = direction.as_dvec3().try_normalize()?;
        // Декоративные чаши шахт и поверхность воды не заменяют рельеф (§3.4).
        let gap = |t: f64| {
            let p = o + d * t;
            triangle_height(hf, p) - p.y
        };
        // Знак от P₀ до отсечения. При равенстве σ = −1 (0x810cd2–ff).
        let mut sign = if gap(0.) < 0. { 1. } else { -1. };
        let mut entry = 0_f64;
        let mut exit = f64::INFINITY;
        for (pos, dir, size) in [(o.x, d.x, hf.w), (o.z, d.z, hf.h)] {
            if dir == 0. {
                if !(0.0..=size as f64).contains(&pos) {
                    return None;
                }
            } else {
                let a = -pos / dir;
                let b = (size as f64 - pos) / dir;
                entry = entry.max(a.min(b));
                exit = exit.min(a.max(b));
            }
        }
        // N-C129 §3.3, 0x810c09–14, 0x810ebf–ee2, 0x811142–15a.
        // Пропускаем пустые шаги над полем, сохраняя сетку P₀ + 2kD.
        // Если последний шаг пересекает кромку, проверяем и саму кромку.
        const STEP: f64 = 2.;
        const PRECISION: f64 = 1e-7;
        let top = (self.range.1 as f64 - o.y) / d.y;
        let bottom = (self.range.0 as f64 - o.y) / d.y;
        if entry > exit || entry > bottom || exit < top {
            return None;
        }
        let mut t = ((top.max(entry) / STEP).ceil() * STEP).min(exit);
        let mut residual = gap(t);
        while sign * residual < 0. {
            let next = (t + STEP).min(exit);
            if next <= t || t >= bottom {
                return None;
            }
            t = next;
            residual = gap(t);
        }
        // Даже при точном совпадении высот меняются оба знака, так что
        // уточнение может продолжиться *вперёд* (0x810ef2–0x810fbb).
        let mut step = -STEP * 0.5;
        while step.abs() >= PRECISION {
            if sign * residual <= 0. {
                step = -step;
                sign = -sign;
            }
            t += step;
            step *= 0.5;
            residual = gap(t);
        }
        // Снаружи карты высота продолжена значением на краю. Луч,
        // закончившийся за этим краем, приказ в мир не порождает.
        // На самой границе учитываем длину последнего выполненного шага.
        let margin = step.abs() * 2.;
        (t >= entry - margin && t <= exit + margin)
            .then(|| (o + d * t.clamp(entry, exit)).as_vec3())
    }
}

/// Диагональ 00–11, как у треугольников scene::emit_cell. Высота поля
/// для коробки модели по-прежнему берётся так же, как для её Transform.
fn triangle_height(hf: &HeightField, p: DVec3) -> f64 {
    let p = p.clamp(
        DVec3::new(0., f64::NEG_INFINITY, 0.),
        DVec3::new(hf.w as f64, f64::INFINITY, hf.h as f64),
    );
    let x = p.x.floor() as i32;
    let z = p.z.floor() as i32;
    let (u, v) = (p.x - x as f64, p.z - z as f64);
    let h00 = hf.vertex(x, z) as f64;
    let h11 = hf.vertex(x + 1, z + 1) as f64;
    if u > v {
        let h10 = hf.vertex(x + 1, z) as f64;
        h00 + (h10 - h00) * u + (h11 - h10) * v
    } else {
        let h01 = hf.vertex(x, z + 1) as f64;
        h00 + (h01 - h00) * v + (h11 - h01) * u
    }
}
