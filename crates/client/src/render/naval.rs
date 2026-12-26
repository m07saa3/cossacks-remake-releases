//! Независимые циклы деталей корабля и шесть сменных корпусов.
use super::*;
use client::logic::{naval::Naval, UnitView};
use std::path::Path;

pub(super) struct Motion {
    idle: (u32, u32),
    walk: Option<(u32, u32)>,
    walk2: Option<(u32, u32)>,
    ladder: Option<Ladder>,
    frame_ms: f32,
}

struct Ladder {
    open: (u32, u32),
    close: (u32, u32),
    idle_open: (u32, u32),
}

impl Motion {
    fn load(model: &importer::UnitModel, frame_ms: f32) -> Option<Self> {
        let clip = |name: &str| {
            model
                .cycles
                .iter()
                .find(|c| c.name == name && c.end < model.frame_count() as u32 && c.end >= c.start)
                .map(|c| (c.start, c.end - c.start + 1))
        };
        let ladder = if model.sid == "ferry_ladder" {
            Some(Ladder {
                open: clip("open")?,
                close: clip("close")?,
                idle_open: clip("idle_open")?,
            })
        } else {
            None
        };
        Some(Self {
            idle: clip("idle").or_else(|| clip("idle_closed"))?,
            walk: clip("walk"),
            walk2: clip("walk2"),
            frame_ms,
            ladder,
        })
    }

    fn pose(&self, unit: UnitView, time: f32, closing: Option<f32>) -> [f32; 3] {
        let frames = time * 1000. / self.frame_ms;
        let mut cycle = self.idle;
        let mut phase = frames;
        if let (Some(ladder), Naval::Ferry { open, opening, .. }) = (&self.ladder, unit.naval) {
            if opening > 0 {
                cycle = ladder.open;
                phase = (sim::transport::OPEN_TRAP_TICKS.saturating_sub(opening) as f32 * 1000.
                    / sim::TICK_RATE as f32
                    / self.frame_ms)
                    .min(cycle.1 as f32 - 1.);
            } else if open {
                cycle = ladder.idle_open;
            } else if let Some(elapsed) = closing {
                let frame = elapsed * 1000. / self.frame_ms;
                if frame < ladder.close.1 as f32 {
                    cycle = ladder.close;
                    phase = frame.min(cycle.1 as f32 - 1.);
                }
            }
        } else if unit.walking {
            if let Some(walk) = self.walk {
                cycle = walk;
                if let Some(next) = self.walk2 {
                    phase %= (walk.1 + next.1) as f32;
                    if phase >= walk.1 as f32 {
                        cycle = next;
                        phase -= walk.1 as f32;
                    }
                }
            }
        }
        [cycle.0 as f32, cycle.1 as f32, phase % cycle.1 as f32]
    }
}

pub(super) struct Ship<T> {
    pub stages: Vec<T>,
    pub rocking: Vec<Quat>,
}

pub(crate) fn offset(sid: &str) -> Option<f32> {
    // _unit_SetShipDummyOffset, unit.script:12195–12228.
    Some(match sid {
        "battleship" => 0.7332,
        "chaika" => 0.3142,
        "ferry" => 0.4224,
        "fishboat" => 0.2376,
        "frigate" => 0.6224,
        "galley" => 0.3542,
        "xebec" => 0.,
        "yacht" => 0.2625,
        "yachttur" => 0.3458,
        _ => return None,
    })
}

pub(super) fn bake(
    dir: &Path,
    sid: &str,
    parts: &mut Vec<importer::UnitPart>,
    limit: u32,
) -> Option<Ship<Vec<BakedPart>>> {
    offset(sid)?;
    let scale = parts.first()?.model.scale;
    let rocking = importer::load_transforms(dir, importer::RACE_UNITS, sid)
        .unwrap_or_default()
        .into_iter()
        .map(|f| {
            let [x, y, z, w] = f.rotation;
            Quat::from_xyzw(-x, z, y, w).normalize()
        })
        .collect();
    // Вариант 0 ребёнка — палуба живого корабля. Остальные варианты
    // образуют пары с одноимёнными мешами корпуса при стройке и гибели.
    let mut stages = Vec::new();
    for (i, suffix) in ["1", "2", "3", "4", "_death1", "_death2"]
        .iter()
        .enumerate()
    {
        let stem = format!("{sid}{suffix}");
        let mut stage = Vec::new();
        match importer::load_model_uncached_full(
            dir,
            importer::RACE_UNITS,
            sid,
            None,
            Some(&format!("{stem}.mesh")),
        ) {
            Ok(mut hull) => {
                hull.sid = stem;
                if let Some(body) = bake_part(&hull, sid, limit) {
                    stage.push(body);
                }
            }
            Err(err) => warn!("{stem}: {err}"),
        }
        if let Some(deck) = parts.iter().find(|p| p.variant == Some(i as u32 + 1)) {
            if let Some(body) = bake_part(&deck.model, sid, limit) {
                stage.push(body);
            }
        }
        stages.push(stage);
    }
    parts.retain(|p| p.variant.is_none_or(|v| v == 0));
    for part in parts.iter_mut() {
        part.variant = None;
    }
    for suffix in [
        "sail", "paddle_l", "paddle_r", "ladder", "flag1", "flag2", "flag3", "flag4",
    ] {
        let name = format!("{sid}_{suffix}");
        if !dir
            .join("data/objects/units/attach")
            .join(format!("{name}.prop"))
            .is_file()
        {
            continue;
        }
        match importer::load_unit(dir, &name) {
            Ok(mut model) => {
                model.scale = scale;
                parts.push(importer::UnitPart {
                    model,
                    variant: None,
                });
            }
            Err(err) => warn!("{name}: {err}"),
        }
    }
    Some(Ship { stages, rocking })
}

pub(super) fn motion(model: &importer::UnitModel) -> Option<Box<Motion>> {
    let ms = if model.sid.ends_with("_sail") {
        30.
    } else {
        33.
    };
    Motion::load(model, ms).map(Box::new)
}

impl ClassParts {
    pub(crate) fn write_ship(
        &mut self,
        slot: u32,
        row: VatInstance,
        unit: UnitView,
        time: f32,
        closing: Option<f32>,
    ) {
        for batch in &mut self.parts {
            // Корпуса и палубы .osm имеют один кадр. Их AAF адресует TLF,
            // а не строки VAT. Для .oss у каждого ребёнка своя шкала.
            let mut value = [[0., 1., 0., row[0][3]], [0.; 4]];
            if let Some(motion) = &batch.motion {
                let [start, len, phase] = motion.pose(unit, time, closing);
                value = [[start, len, phase, row[0][3]], [0.; 4]];
            }
            batch.write(slot, value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn naval_import_bakes_hulls_decks_and_ladder() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        let shared = load_shared(&dir, VAT_TEXTURE_LIMIT);
        for sid in [
            "battleship",
            "chaika",
            "ferry",
            "fishboat",
            "frigate",
            "galley",
            "xebec",
            "yacht",
            "yachttur",
        ] {
            let model = bake_class(&dir, sid, 0, &shared);
            let ship = model.ship.unwrap();
            let parts = model.parts.unwrap();
            println!(
                "{sid}: {} parts, {} rocking frames, stages {:?}, bounds {:?} {:?}",
                parts.len(),
                ship.rocking.len(),
                ship.stages.iter().map(Vec::len).collect::<Vec<_>>(),
                parts[0].aabb.min(),
                parts[0].aabb.max()
            );
            assert!(parts.len() >= 3, "{sid}: корпус, палуба и парус");
            assert!(ship.stages.iter().all(|stage| stage.len() == 2), "{sid}");
            assert!(parts.iter().all(|part| part.variant.is_none()));
            if sid == "ferry" {
                let ladder = parts
                    .iter()
                    .find_map(|p| p.motion.as_ref()?.ladder.as_ref())
                    .unwrap();
                assert_eq!(ladder.open.1, 40);
                assert_eq!(ladder.close.1, 39);
            }
        }
    }
}
