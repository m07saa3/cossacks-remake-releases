//! Самопоиск сухопутного стрелка на марше. Игра выбирает объект в ячейке
//! до проверки границ кольца (unit.script:4872–4889,5175–5210).

use super::acquire::{can_retreat, open_candidate, squad_fallback};
use super::range::region_reachable;
use super::*;
use crate::grid::ScanGrid;

pub(super) enum Choice {
    Attack(Target),
    Retreat(V2),
    Alert,
}

/// Буферы одного прохода acquire. Сетка живёт в Scratch, а счётчики
/// загружаются только при первом поиске стрелка с малым минимумом.
#[derive(Default)]
pub(super) struct Search {
    candidates: Vec<Target>,
    counts: Vec<u32>,
}

struct Scanner<'a> {
    grid: &'a ScanGrid,
    topo: &'a Topology,
    enemies: u16,
    shooter: usize,
    pos: V2,
    region: Option<u16>,
    range: Fx,
    melee: bool,
}

impl Search {
    pub(super) fn choose(
        &mut self,
        w: &mut World,
        i: usize,
        grid: &ScanGrid,
        topo: &Topology,
        enemies: u16,
        search: Fx,
    ) -> Option<Choice> {
        let u = &w.units[i];
        let min = w.class_of(u).min_attack_radius();
        let scanner = Scanner {
            grid,
            topo,
            enemies,
            shooter: i,
            pos: u.pos,
            region: topo.region_at(u.pos),
            range: crate::upgrade::max_attack_radius_of(w, u.owner, u.class),
            melee: min < melee_radius(),
        };
        // unit.script:7259–7287. Сначала короткое кольцо, затем полный
        // поиск. Только при отсутствии цели проверяется угроза внутри m.
        if scanner.melee && self.counts.is_empty() {
            self.counts.resize(w.units.len(), 0);
            for ally in &w.units {
                if let Some(Target::Unit(id)) = ally.chase.filter(|_| ally.is_playable()) {
                    self.counts[id.index as usize] += 1;
                }
            }
        }
        // miscext.script:7–53: движущийся отряд сначала проверяет
        // агрессию в пределах оружия. Захват — в следующее окно поиска.
        let squad = u.squad.map(|s| s as usize).filter(|&s| w.squads[s].alive);
        if let Some(s) = squad {
            if !w.squads[s].aggressive && w.squads[s].moving {
                return self
                    .ring(w, &scanner, Fx::ZERO, scanner.range)
                    .map(|_| Choice::Alert);
            }
        }
        let mut found = None;
        if scanner.melee {
            let short = min + Fx::from_num(3) / 8;
            let short = short + search_height_bonus(w.map.height_at(scanner.pos), short);
            found = self.ring(w, &scanner, min, short);
        }
        if let Some(target) = found.or_else(|| self.ring(w, &scanner, min, search)) {
            if let Some(id) = target.unit().filter(|_| !self.counts.is_empty()) {
                self.counts[id.index as usize] += 1;
            }
            return Some(Choice::Attack(target));
        }
        let u = &w.units[i];
        if min > Fx::ZERO
            && !u.stand_ground
            && crate::upgrade::speed_of(w, u.owner, u.class) > Fx::ZERO
        {
            let retreat = can_retreat(u.stand_ticks) || w.player(u.owner).difficulty() <= 1; // normal, dmscript.global:783
            if let Some(threat) = self.ring(w, &scanner, Fx::ZERO, min) {
                return retreat.then(|| Choice::Retreat(w.target_pos(threat).unwrap()));
            }
        }
        squad_fallback(w, i).map(Choice::Attack)
    }

    fn ring(&mut self, w: &mut World, s: &Scanner<'_>, min: Fx, max: Fx) -> Option<Target> {
        let u = &w.units[s.shooter];
        let upper = if !s.melee && u.stand_ticks <= range::STAND_FULL {
            max - range::max_radius_disp() * u.uniqrnd // unit.script:5150–5156
        } else {
            max
        };
        if upper <= min {
            return None;
        }
        let (cx, cy) = ScanGrid::cell_of(s.pos);
        let (x0, y0, x1, y1) = s.grid.window(cx, cy, ScanGrid::ring_radius(max));
        let mut best = None;
        let mut nearest = Fx::MAX;
        for x in x0..=x1 {
            for y in y0..=y1 {
                let owners = s.grid.mask(x, y) & s.enemies;
                if owners == 0 {
                    continue;
                }
                let Some(target) = self.cell(w, s, s.grid.cell(x, y), owners) else {
                    continue;
                };
                let d2 = (w.target_pos(target)? - s.pos).len_sq();
                if d2 <= min * min || d2 >= upper * upper {
                    continue;
                }
                nearest = nearest.min(d2);
                let count = if s.melee {
                    target.unit().map_or(0, |id| self.counts[id.index as usize])
                } else {
                    0
                };
                let score = d2 * (Fx::ONE + Fx::from_num(count) / 8);
                if best.is_none_or(|(value, _)| score < value) {
                    best = Some((score, target));
                    // unit.script:5183–5210, dmscript.global:55.
                    if s.melee && nearest < Fx::from_num(4) {
                        return Some(target);
                    }
                }
            }
        }
        best.map(|(_, target)| target)
    }

    fn cell(
        &mut self,
        w: &mut World,
        s: &Scanner<'_>,
        entries: &[u32],
        owners: u16,
    ) -> Option<Target> {
        let shooter = &w.units[s.shooter];
        let owner = shooter.owner;
        let class = shooter.class;
        for enemy in 0..crate::world::MAX_PLAYERS {
            if owners & (1 << enemy) == 0 {
                continue;
            }
            self.candidates.clear();
            for &entry in entries {
                let target = if let Some(j) = ScanGrid::unit_of(entry) {
                    let u = &w.units[j];
                    if j == s.shooter || u.owner as usize != enemy {
                        continue;
                    }
                    Target::Unit(UnitId {
                        index: entry,
                        generation: u.generation,
                    })
                } else {
                    let index = entry & !ScanGrid::BUILDING;
                    let b = &w.buildings[index as usize];
                    if b.owner as usize != enemy {
                        continue;
                    }
                    Target::Building(crate::building::BuildingId {
                        index,
                        generation: b.generation,
                    })
                };
                self.candidates.push(target);
            }
            if !self
                .candidates
                .iter()
                .any(|&t| w.classes[class as usize].can_kill(w.target_material(t)))
            {
                continue;
            }
            // unit.script:4872–4877. Один бросок на подходящий список
            // владельца, затем циклический перебор до первого кандидата.
            let start = (crate::projectile::random_unit(w) * self.candidates.len() as i64)
                .to_num::<usize>();
            for &target in self.candidates[start..]
                .iter()
                .chain(&self.candidates[..start])
            {
                let pos = w.target_pos(target)?;
                if !w.classes[class as usize].can_kill(w.target_material(target))
                    || (w.peace_mode() && !w.peace_cell_ok(owner, pos))
                    || !region_reachable(w, s.shooter, s.topo, s.region, false, s.range, pos)
                    || !open_candidate(w, s.shooter, target, pos)
                {
                    continue;
                }
                return Some(target);
            }
        }
        None
    }
}
