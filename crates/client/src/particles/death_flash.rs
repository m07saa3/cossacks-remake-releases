//! Два одноразовых слоя на одном якоре здания (fx.tree:397–416).

use super::Batch;
use bevy::prelude::*;
use std::time::Duration;

#[cfg(test)]
mod tests;

// source.pfx:1599–1605,1642–1651 и :1668–1674,1711–1726.
// По одному кадру при 20 и 10 fps. StartTime кольца отсчитывается
// от общего запуска, а AlphaTime=1 не продлевает его видимый кадр.
const FLARE_END: Duration = Duration::from_millis(50);
const RING_START: Duration = Duration::from_millis(100);
const RING_LIFE: Duration = Duration::from_millis(100);
// particles.md §§7.2,11.1: рабочая трактовка PixelRatio, у обоих
// источников поправка фиксирована (-30), RNG не нужен.
const FLARE_WIDTH: f32 = 256. / (80. - 30.);
const RING_WIDTH: f32 = 256. / (50. - 30.);

#[derive(Component)]
pub(crate) struct DeathFlash {
    pub(super) origin: Vec2,
    started: Duration,
}

impl DeathFlash {
    pub(crate) fn new(pos: (f32, f32), started: Duration) -> Self {
        Self {
            origin: pos.into(),
            started,
        }
    }

    pub(super) fn finished(&self, now: Duration) -> bool {
        now.saturating_sub(self.started) >= RING_START + RING_LIFE
    }

    pub(super) fn paint(&self, batch: &mut Batch, center: Vec3, now: Duration) {
        let age = now.saturating_sub(self.started);
        if age < FLARE_END {
            batch.flare(center, FLARE_WIDTH);
        } else if age >= RING_START && !self.finished(now) {
            // source.pfx:1714–1723. До парной съёмки предполагаем масштаб
            // множителем и линейную альфу за видимый кадр (§11.2–11.3).
            let t = (age - RING_START).div_duration_f32(RING_LIFE);
            batch.ring(center, RING_WIDTH * (0.1 + 9.9 * t), 0.025 * (1. - t));
        }
    }
}
