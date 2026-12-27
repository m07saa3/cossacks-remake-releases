//! N-C64. Визуальное окно исходного клипа, без обращения к часам сима.
//! Все индексы абсолютные в общем атласе класса, один шаг равен строке VAT.
use super::{cycle_fps, Animator, CycleSample, Mode, Slot};
use crate::logic::{
    aclplay::{frame_phase, BLEND_MAX_FRAMES, BLEND_MIN_FRAMES},
    interp::Corpse,
};

/// Два ряда инстанса. Вторая пара строк никогда не зацикливается.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub current: CycleSample,
    pub previous: Option<(u32, u32, f32)>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Blend {
    start: u32,
    end: u32,
    cursor: u32,
    since: f32,
    frame_secs: f32,
    fraction: f32,
}

impl Blend {
    // 0x00569eb0, initial.inc:17–19. Обычная смена без отложенного старта.
    fn window(old: CycleSample) -> Option<(u32, u32)> {
        let span = old.len.checked_sub(1)?;
        if span == 0 {
            return None;
        }
        let max = BLEND_MAX_FRAMES.min(span);
        let min = BLEND_MIN_FRAMES.min(max);
        let current = (old.phase as u32).min(span);
        let left = max.min(span - current);
        let start = if left >= min {
            current
        } else if left > min / 2 {
            span - min
        } else {
            0
        };
        let first = old.start + start;
        Some((first, first + left.max(min)))
    }

    fn progress(self, now: f32) -> f32 {
        self.fraction + frame_phase(now - self.since, self.frame_secs)
    }

    fn row(self, now: f32, fraction: f32) -> u32 {
        // Тот же такт и дробь, что у текущего клипа (0x00552206–0x00552236).
        // Целый шаг восстанавливаем после вычитания общей дроби: при сдвиге
        // фазы петли один и тот же кадр может округлиться по разные стороны
        // границы. Усечение независимого счётчика теряло целый кадр.
        self.cursor + (self.progress(now) - fraction).round() as u32
    }

    fn switch(
        old: CycleSample,
        new: CycleSample,
        active: Option<Self>,
        now: f32,
        frame_secs: f32,
        target_loops: bool,
    ) -> Option<Self> {
        // При быстрой повторной смене сохраняется уже захваченный источник,
        // а новая пара границ может лишь укоротить окно (0x0056a168).
        let source = active.map(|b| (b, b.row(now, old.phase.fract())));
        let (start, mut end, cursor) = match source {
            Some((b, q)) if q <= b.end => (b.start, b.end, q),
            _ => {
                let (a, b) = Self::window(old)?;
                (a, b, a)
            }
        };
        let local = new.phase as u32;
        if cursor == new.start + local {
            return None;
        }
        // Конец одноразового клипа ограничивает окно. У боевой ходьбы
        // наступает следующий шаг, даже если приказ пришёл на предпоследнем кадре.
        if !target_loops {
            let left = new.len.saturating_sub(local + 1);
            if left > 0 {
                end = end.min(cursor + left);
            }
        }
        Some(Self {
            start,
            end,
            cursor,
            since: now,
            frame_secs,
            fraction: new.phase.fract(),
        })
    }

    // Одна дробь кадра для обеих пар выборок (0x00552206–0x00552290).
    fn rows(self, now: f32, fraction: f32) -> Option<(u32, u32, f32)> {
        let q = self.row(now, fraction);
        if q >= self.end {
            return None;
        }
        let w = ((self.end - q) as f32 - fraction) / (self.end - self.start) as f32;
        Some((q, (q + 1).min(self.end), w.clamp(0.0, 1.0)))
    }
}

impl Animator {
    // Для класса с контроллером применяется целый такт актёра
    // (0x00568baf–0x00568bc7) и в клипе, и в его исходном окне.
    pub(super) fn death_frame_secs(&self, class: u16, cc: &super::ClassCycles, seed: u64) -> f32 {
        self.states(class).map_or_else(
            || cc.death_fps(seed).recip(),
            |cs| cs.frame_secs(super::death_factor(seed)),
        )
    }

    pub(super) fn next_blend(&self, old: &Slot, next: &Slot, direct_attack: bool) -> Option<Blend> {
        // ontagstates.inc:294–358,479–514. У обычного покоя и атаки
        // окно сброшено явно. Work означает работу у ресурса или постройки.
        if matches!(next.mode, Mode::Idle | Mode::Attack { .. }) {
            return None;
        }
        let active = old
            .blend
            .filter(|b| b.progress(self.clock) < (b.end - b.cursor + 1) as f32);
        if old.mode == next.mode
            && old.ready == next.ready
            && old.carried == next.carried
            && old.state == next.state
        {
            return active;
        }
        let from = self.sample_slot(old.class, Some(old))?;
        let to = self.sample_slot(next.class, Some(next))?;
        if (from.start, from.len) == (to.start, to.len) {
            return active;
        }
        let dt = match next.mode {
            Mode::Work { period, .. } => period / to.len as f32,
            _ if next.cursor.is_some() => next.acl_frame_secs,
            _ => cycle_fps(
                self.class(next.class)?.fps,
                self.mode_factor(next.class, next.mode),
            )
            .recip(),
        };
        let armed_walk = direct_attack
            && matches!(next.mode, Mode::Walk)
            && next.state.is_some()
            && self.states(next.class)?.approach(next.weapon_slot) == next.state;
        Blend::switch(from, to, active, self.clock, dt, armed_walk)
    }

    pub fn pose(&self, i: usize, class: u16) -> Option<Pose> {
        let slot = self
            .slots
            .get(i)
            .and_then(Option::as_ref)
            .filter(|s| s.class == class);
        let current = self.sample_slot(class, slot)?;
        let previous = slot
            .and_then(|s| s.blend)
            .and_then(|b| b.rows(self.clock, current.phase.fract()));
        Some(Pose { current, previous })
    }

    /// Вызывать до on_tick, пока прежнее поколение ещё имеет слот.
    pub fn begin_death(&self, corpse: &mut Corpse, artillery: bool) {
        corpse.blend = None;
        // ontagstates.inc:582–599: у артиллерии немедленный сброс.
        if artillery {
            return;
        }
        let i = corpse.id.index as usize;
        let Some(slot) = self
            .slots
            .get(i)
            .and_then(Option::as_ref)
            .filter(|s| s.id == corpse.id && s.class == corpse.class)
        else {
            return;
        };
        let Some(cc) = self.class(slot.class).filter(|cc| !cc.deaths.is_empty()) else {
            return;
        };
        let Some(old) = self.sample_slot(slot.class, Some(slot)) else {
            return;
        };
        let Some(new) = self.death_sample(slot.class, corpse.seed, 0.0) else {
            return;
        };
        corpse.blend = Blend::switch(
            old,
            new,
            slot.blend,
            self.clock,
            self.death_frame_secs(slot.class, cc, corpse.seed),
            false,
        )
        .map(|b| Blend { since: 0.0, ..b });
    }

    pub fn death_pose(&self, corpse: &Corpse) -> Option<Pose> {
        let current = self.death_sample(corpse.class, corpse.seed, corpse.age)?;
        let previous = corpse
            .blend
            .and_then(|b| b.rows(corpse.age, current.phase.fract()));
        Some(Pose { current, previous })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(start: u32, len: u32, phase: f32) -> CycleSample {
        CycleSample { start, len, phase }
    }

    #[test]
    fn blend_window_uses_the_remaining_rows_instead_of_a_seed() {
        // revision-props-vs-importer.md §9.2, общая база клипов ненулевая.
        for (current, start, end) in [
            (4, 4, 12),
            (12, 12, 19),
            (13, 13, 19),
            (14, 13, 19),
            (15, 13, 19),
            (16, 0, 6),
        ] {
            assert_eq!(
                Blend::window(clip(101, 20, current as f32)),
                Some((101 + start, 101 + end))
            );
        }
        assert_eq!(Blend::window(clip(20, 1, 0.0)), None);
        assert_eq!(Blend::window(clip(20, 4, 2.0)), Some((20, 23)));
    }

    #[test]
    fn blend_retargets_the_existing_source_and_checks_absolute_indices() {
        let old = clip(100, 20, 4.0);
        let capture = |to| Blend::switch(old, to, None, 0., 1., false);
        assert!(capture(clip(102, 20, 2.)).is_none());
        let start = capture(clip(200, 20, 4.)).unwrap();
        assert_eq!(start.rows(0., 0.), Some((104, 105, 1.)));
        assert_eq!(start.rows(3.5, 0.5), Some((107, 108, 0.5625)));
        assert_eq!(start.rows(8., 0.), None);
        let shorter = Blend::switch(
            clip(200, 20, 7.),
            clip(300, 4, 1.),
            Some(start),
            3.,
            1.,
            false,
        )
        .unwrap();
        assert_eq!(shorter.rows(4., 0.), Some((108, 109, 0.2)));
        assert_eq!(shorter.rows(5., 0.), None);
        // Положительный остаток укорачивает, нулевой не отменяет окно.
        assert_eq!(capture(clip(200, 2, 1.)).unwrap().end, 112);
    }

    #[test]
    fn armed_walk_blends_across_the_stride_boundary() {
        let old = clip(153, 50, 17.4);
        let walk = clip(26, 24, 22.4);
        let blend = Blend::switch(old, walk, None, 0., 1., true).unwrap();
        let (a, b, weight) = blend.rows(2., 0.4).unwrap();
        assert_eq!((a, b), (172, 173));
        assert!((weight - 0.7).abs() < 1e-6);
        assert!(blend.rows(8., 0.4).is_none());
    }

    #[test]
    fn blend_matches_the_actor_at_exact_frame_boundaries() {
        use crate::logic::aclplay;
        let cs = aclplay::tests::fixture();
        let state = cs.state("walk").unwrap();
        let cur = aclplay::Cursor {
            trans: cs.enter(Some(state), state).unwrap(),
            since: 0.,
            seed: 0,
            phase01: 0.,
        };
        for dt in [0.033_f32, 0.026] {
            let b = Blend::switch(clip(100, 20, 4.), clip(0, 20, 0.), None, 0., dt, false).unwrap();
            for i in [1, 5, 7, 8] {
                let elapsed = i as f32 * dt;
                let phase = cs.sample(&cur, elapsed, dt).unwrap().phase;
                assert_eq!(phase, i as f32);
                let expected = (i < 8).then_some((104 + i, 105 + i, (8 - i) as f32 / 8.));
                assert_eq!(b.rows(elapsed, phase.fract()), expected, "{dt} × {i}");
            }
            let end = 8. * dt;
            let before = end.next_down();
            let f = cs.sample(&cur, before, dt).unwrap().phase.fract();
            let (q, next, w) = b.rows(before, f).unwrap();
            assert_eq!((q, next), (111, 112));
            assert!(w > 0. && w < 1e-5);
            let after = end.next_up();
            let f = cs.sample(&cur, after, dt).unwrap().phase.fract();
            assert!(b.rows(after, f).is_none());
        }
    }

    #[test]
    fn blend_samples_at_actor_rate_between_ticks() {
        for (old_phase, span) in [(4., 8.), (12., 7.), (13., 6.)] {
            let b = Blend::switch(
                clip(0, 20, old_phase),
                clip(100, 20, 0.),
                None,
                0.,
                0.033,
                false,
            )
            .unwrap();
            let last = b.rows((span - 0.5) * 0.033, 0.5).unwrap();
            assert_eq!(last.1, b.end);
            assert!((last.2 - 0.5 / span).abs() < 1e-6);
            assert!(b.rows(span * 0.033 + 1e-6, 0.).is_none());
        }
    }
}
