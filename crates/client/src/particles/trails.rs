//! История видимых на кадре положений. Ключ обязательно включает поколение:
//! после переиспользования слота старая лента гаснет отдельно от новой.

use super::{Batch, Timeline, LIMIT};
use bevy::prelude::*;
use client::logic::projectiles::TrailKind;
use std::collections::{HashMap, VecDeque};

// source.pfx:1739–1759,1776–1796,2312–2332. Четыре вершины на звено.
const LIFE: f64 = 0.2;
const STEP: f32 = 0.05;
const MAX_POINTS: usize = 150 / 4 + 1;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Source {
    Slot(usize, u32),
    Chunk(Entity),
    Decoration(u64),
}

#[derive(Clone, Copy)]
struct Point {
    pos: Vec3,
    time: f64,
}

struct Track {
    kind: TrailKind,
    born: f64,
    points: VecDeque<Point>,
    head: Option<Vec3>,
}

#[derive(Default)]
pub(super) struct Tracks {
    active: HashMap<Source, Track>,
    epoch: u64,
    now: f64,
}

impl Tracks {
    pub(super) fn empty(&self) -> bool {
        self.active.is_empty()
    }

    pub(super) fn begin(&mut self, timer: &Timeline) {
        if self.epoch != timer.epoch {
            self.active.clear();
            self.epoch = timer.epoch;
        }
        self.now = timer.elapsed;
        let cutoff = self.now - LIFE;
        self.active.retain(|_, track| {
            track.head = None;
            // Одну опорную точку за отсечкой оставляем для плавного обрезания.
            while track.points.get(1).is_some_and(|p| p.time <= cutoff) {
                track.points.pop_front();
            }
            track.points.back().is_some_and(|p| p.time > cutoff)
        });
    }

    pub(super) fn fragment(&mut self, key: Source, pos: Vec3) {
        self.observe(key, TrailKind::Fragment, pos);
    }

    // После повторного появления в зоне видимости не восстанавливаем
    // отрезок движения через скрытые клетки.
    pub(super) fn hide(&mut self, key: Source) {
        self.active.remove(&key);
    }

    pub(super) fn observe(&mut self, key: Source, kind: TrailKind, pos: Vec3) {
        if self.active.len() >= LIMIT && !self.active.contains_key(&key) {
            return;
        }
        let track = self.active.entry(key).or_insert_with(|| Track {
            kind,
            born: self.now,
            points: VecDeque::new(),
            head: None,
        });
        track.head = Some(pos);
        if let Some(last) = track.points.back() {
            if pos.distance_squared(last.pos) < STEP * STEP {
                return;
            }
        }
        if track.points.len() == MAX_POINTS {
            track.points.pop_front();
        }
        track.points.push_back(Point {
            pos,
            time: self.now,
        });
    }

    pub(super) fn paint(&self, batch: &mut Batch, visible: impl Fn(Vec3) -> bool) {
        for track in self.active.values() {
            let (width, tint) = match track.kind {
                TrailKind::Pale => (0.1, [1., 1., 1., 0.2]),
                // Diffuse.w = 0,5 умножается на Alpha = 0,2.
                TrailKind::Fragment => (0.05, [0.5, 0.5, 0.5, 0.1]),
                TrailKind::Ember => (0.1, [0.5, 0.25, 0., 0.3]),
                // Author-designed arrow ribbon (M4-arrow-visual §6.1).
                TrailKind::Arrow => (0.075, [0.76, 0.86, 0.98, 0.42]),
            };
            if let Some(p) = track
                .head
                .filter(|&p| track.kind == TrailKind::Ember && visible(p))
            {
                batch.ember(p, pulse(self.now - track.born));
            }
            let fade = |time: f64| (1. - (self.now - time) / LIFE).clamp(0., 1.) as f32;
            // Each endpoint is shared by two adjacent segments. Keep the
            // visibility result only for the current paint (camera and FOW may change).
            let mut previous_visible = None;
            let head = track
                .head
                .filter(|_| matches!(track.kind, TrailKind::Arrow | TrailKind::Ember))
                .filter(|&pos| track.points.back().is_some_and(|p| p.pos != pos))
                .map(|pos| Point {
                    pos,
                    time: self.now,
                });
            let ends = track.points.iter().skip(1).chain(head.iter());
            for (from, to) in track.points.iter().zip(ends) {
                let cutoff = self.now - LIFE;
                let a = if from.time < cutoff {
                    let f = (cutoff - from.time) / (to.time - from.time);
                    from.pos.lerp(to.pos, f as f32)
                } else {
                    from.pos
                };
                // Не протягиваем полосу через закрытые туманом клетки.
                let start_visible = previous_visible.unwrap_or_else(|| visible(a));
                let end_visible = visible(to.pos);
                previous_visible = Some(end_visible);
                if !start_visible || !end_visible {
                    continue;
                }
                let n = (a.distance(to.pos) * 2.).ceil().clamp(1., 64.) as u32;
                if (1..n).all(|i| visible(a.lerp(to.pos, i as f32 / n as f32))) {
                    batch.ribbon(a, to.pos, width, tint, [fade(from.time), fade(to.time)]);
                }
            }
        }
    }
}

// source.pfx:2274–2300, симметричная огибающая 50 + 5 + 50 мс.
fn pulse(age: f64) -> f32 {
    let t = age.rem_euclid(0.105);
    0.1 + 0.9 * (t.min(0.105 - t) / 0.05).min(1.) as f32
}

#[cfg(test)]
mod tests;
