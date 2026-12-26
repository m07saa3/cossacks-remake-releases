//! N-C70b. Замена объекта по units/unit.inc/ontagstates.inc:593–599.

use super::{death_factor, once_at_phase, CycleRange, Pose};
use crate::logic::aclplay::frame_phase;
use importer::acl::ObjectAnim;

/// Пять классов с bartillery в unit.script:1725,1757,1788,1815,1847.
pub fn sid(live: &str) -> Option<&'static str> {
    Some(match live {
        "cannon" => "cannon_death",
        "howitzer" => "howitzer_death",
        "mortar" => "mortar_death",
        "multicannon" => "multicannon_death",
        "framegun" => "framegun_death",
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug)]
pub struct Clip {
    range: CycleRange,
    interval_ms: u32,
}

impl Clip {
    /// Проверяем именно переход контроллера. В частности, у framegun_death
    /// есть AAF, но нет записи в acl.lib (anim-orphans.md §5.2).
    pub fn resolve(object: &ObjectAnim, rows: u32) -> Option<Self> {
        let play = object.play("death")?;
        let [step] = play.steps.as_slice() else {
            return None;
        };
        let cycle = object.clip(&step.clip)?;
        if !cycle.name.eq_ignore_ascii_case("death") || cycle.end < cycle.start || cycle.end >= rows
        {
            return None;
        }
        Some(Self {
            range: CycleRange {
                start: cycle.start,
                len: cycle.end - cycle.start + 1,
            },
            interval_ms: object.interval_ms,
        })
    }

    fn period_ms(self, seed: u64) -> f32 {
        // cossacks.exe:0x00568bb5,0x004a6a62 — сначала округляется такт.
        (self.interval_ms as f32 / death_factor(seed))
            .round_ties_even()
            .max(1.)
    }

    pub fn pose(self, seed: u64, age: f32) -> Pose {
        let frames = frame_phase(age, self.period_ms(seed) / 1000.);
        Pose {
            current: once_at_phase(self.range, frames),
            // Модели не делят строки VAT. Явный сброс в ontagstates.inc:598.
            previous: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_period_end_hold_and_no_inherited_pose() {
        let clip = Clip {
            range: CycleRange { start: 1, len: 23 },
            interval_ms: 33,
        };
        let mut periods = std::collections::BTreeSet::new();
        for seed in 0..1000 {
            let ms = clip.period_ms(seed);
            periods.insert(ms as u32);
            assert_eq!(ms, (33. / death_factor(seed)).round_ties_even());
            let start = clip.pose(seed, 0.);
            assert!(start.previous.is_none());
            assert_eq!(start.current.phase, 0.);
            assert_eq!(clip.pose(seed, ms / 1000.).current.phase, 1.);
            assert_eq!(clip.pose(seed, 10.).current.phase, 22.);
        }
        assert_eq!(periods.first(), Some(&25));
        assert_eq!(periods.last(), Some(&47));
    }
}
