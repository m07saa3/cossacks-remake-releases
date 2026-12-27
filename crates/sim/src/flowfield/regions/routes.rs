//! Опыт N-P36 §6.2. Зоны отдельны от графа ИИ. Внутри квадрата S×S
//! разбиение по фактической связности, между квадратами — проверенные шаги.
use super::{CellMask, Components, BLOCKED};
use crate::flowfield::{compute, step_allowed, DIR_NONE, LOCAL_CAP, NB, NBUCKETS};
use std::collections::BTreeMap;

const CONTACT_ORDER: [usize; 8] = [1, 0, 3, 2, 7, 5, 6, 4];

#[derive(Clone, Copy, Debug)]
struct Contact {
    from: usize,
    to: usize,
    direction: u8,
}

#[derive(Default, Debug, Clone)]
struct Zone {
    center: (i32, i32),
    cells: Vec<usize>,
    neighbors: BTreeMap<u32, Vec<Contact>>,
}

impl Zone {
    fn center(&self, width: usize) -> (i32, i32) {
        let (mut sx, mut sy) = (0i128, 0i128);
        for &i in &self.cells {
            sx += (i % width) as i128;
            sy += (i / width) as i128;
        }
        let n = self.cells.len() as i128;
        let i = *self
            .cells
            .iter()
            .min_by_key(|&&i| {
                let x = n * (i % width) as i128 - sx;
                let y = n * (i / width) as i128 - sy;
                (x * x + y * y, i)
            })
            .unwrap();
        ((i % width) as i32, (i / width) as i32)
    }

    fn distance(&self, other: &Self) -> i128 {
        let x = i128::from(self.center.0) - i128::from(other.center.0);
        let y = i128::from(self.center.1) - i128::from(other.center.1);
        x * x + y * y
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Graph {
    width: usize,
    side: usize,
    labels: Vec<u32>,
    zones: Vec<Zone>,
    waves: BTreeMap<u32, Vec<(u32, u32)>>,
    depths: Vec<u32>,
    exits: BTreeMap<(u32, u32), Contact>,
    fields: BTreeMap<usize, Vec<u8>>,
}

impl Graph {
    pub(crate) fn build(mask: &CellMask) -> Self {
        // lib/miscext2.script:1615–1623, cossacks.exe:0x7dce05–0x7dce39.
        let side = crate::zones::zone_size_tiles(mask.width() as u32 / 2, mask.height() as u32 / 2);
        let width = mask.width() as usize;
        let mut labels = Components::build(mask, side).labels;
        let mut zones = Vec::<Zone>::new();
        let mut numbers = BTreeMap::new();
        for y0 in (0..mask.height()).step_by(side as usize) {
            for x0 in (0..mask.width()).step_by(side as usize) {
                for y in y0..(y0 + side).min(mask.height()) {
                    for x in x0..(x0 + side).min(mask.width()) {
                        let i = y as usize * width + x as usize;
                        if labels[i] == BLOCKED {
                            continue;
                        }
                        let id = *numbers.entry(labels[i]).or_insert_with(|| {
                            zones.push(Zone::default());
                            (zones.len() - 1) as u32
                        });
                        labels[i] = id;
                        zones[id as usize].cells.push(i);
                    }
                }
            }
        }
        for zone in &mut zones {
            zone.center = zone.center(width);
        }
        for x in 0..mask.width() {
            for y in 0..mask.height() {
                if !matches!(x % side, 0)
                    && x % side != side - 1
                    && y % side != 0
                    && y % side != side - 1
                {
                    continue;
                }
                let from = y as usize * width + x as usize;
                let a = labels[from];
                if a == BLOCKED {
                    continue;
                }
                for k in CONTACT_ORDER {
                    if !step_allowed(mask, x, y, k) {
                        continue;
                    }
                    let (dx, dy) = NB[k];
                    let to = (y + dy) as usize * width + (x + dx) as usize;
                    let b = labels[to];
                    if a != b {
                        zones[a as usize]
                            .neighbors
                            .entry(b)
                            .or_default()
                            .push(Contact {
                                from,
                                to,
                                direction: k as u8,
                            });
                    }
                }
            }
        }
        Self {
            width,
            side: side as usize,
            depths: vec![BLOCKED; labels.len()],
            labels,
            zones,
            waves: BTreeMap::new(),
            exits: BTreeMap::new(),
            fields: BTreeMap::new(),
        }
    }

    // cossacks.exe:0x7e0880–0x7e0ac7. Фронт раскрывается в порядке
    // номера. При равенстве глубины и расстояния сохраняется первый.
    fn wave(&self, goal: u32) -> Vec<(u32, u32)> {
        let mut result = vec![(BLOCKED, BLOCKED); self.zones.len()];
        result[goal as usize] = (0, goal);
        let mut front = vec![goal];
        let mut next = Vec::new();
        while !front.is_empty() {
            front.sort_unstable();
            for u in front.drain(..) {
                let zone = &self.zones[u as usize];
                let depth = result[u as usize].0 + 1;
                for &v in zone.neighbors.keys() {
                    let (d, old) = &mut result[v as usize];
                    if *d == BLOCKED {
                        *d = depth;
                        *old = u;
                        next.push(v);
                    } else if *d == depth {
                        let neighbor = &self.zones[v as usize];
                        if neighbor.distance(zone) < neighbor.distance(&self.zones[*old as usize]) {
                            *old = u;
                        }
                    }
                }
            }
            std::mem::swap(&mut front, &mut next);
        }
        result
    }

    fn fill_depths(&mut self, mask: &CellMask, id: u32) {
        let (x, y) = self.zones[id as usize].center;
        let center = y as usize * self.width + x as usize;
        if self.depths[center] == 0 {
            return;
        }
        self.depths[center] = 0;
        let mut queue = vec![center];
        let mut pos = 0;
        while pos < queue.len() {
            let i = queue[pos];
            pos += 1;
            let x = (i % self.width) as i32;
            let y = (i / self.width) as i32;
            for (k, &(dx, dy)) in NB.iter().enumerate() {
                if step_allowed(mask, x, y, k) {
                    let j = (y + dy) as usize * self.width + (x + dx) as usize;
                    if self.labels[j] == id && self.depths[j] == BLOCKED {
                        self.depths[j] = self.depths[i] + 1;
                        queue.push(j);
                    }
                }
            }
        }
    }

    fn exit(&mut self, mask: &CellMask, from: u32, to: u32) -> Option<Contact> {
        if let Some(&exit) = self.exits.get(&(from, to)) {
            return Some(exit);
        }
        self.fill_depths(mask, from);
        self.fill_depths(mask, to);
        // cossacks.exe:0x7da2fd–0x7da300. Только строгое улучшение.
        let exit = *self.zones[from as usize]
            .neighbors
            .get(&to)?
            .iter()
            .min_by_key(|c| self.depths[c.from] + self.depths[c.to])?;
        self.exits.insert((from, to), exit);
        Some(exit)
    }

    fn local_index(&self, i: usize) -> usize {
        (i / self.width % self.side) * self.side + i % self.width % self.side
    }

    fn local_field(&self, id: u32, goal: usize) -> Vec<u8> {
        let mut local = CellMask::empty_area(self.side as i32, self.side as i32);
        for &cell in &self.zones[id as usize].cells {
            let i = self.local_index(cell);
            local.set((i % self.side) as i32, (i / self.side) as i32, true);
        }
        compute(
            &local,
            self.local_index(goal) as u32,
            &mut Vec::new(),
            &mut vec![Vec::new(); NBUCKETS],
        )
    }

    pub(crate) fn direction(&mut self, mask: &CellMask, pos: usize, goal: usize) -> Option<u8> {
        let from = *self.labels.get(pos)?;
        let to = *self.labels.get(goal)?;
        if from == BLOCKED || to == BLOCKED || pos == goal {
            return None;
        }
        if !self.waves.contains_key(&to) {
            if self.waves.len() >= super::super::CAP {
                self.waves.clear();
            }
            self.waves.insert(to, self.wave(to));
        }
        let next = self.waves[&to][from as usize].1;
        if next == BLOCKED {
            return None;
        }
        let target = if next == from {
            goal
        } else {
            let exit = self.exit(mask, from, next)?;
            if exit.from == pos {
                return Some(exit.direction);
            }
            exit.from
        };
        if !self.fields.contains_key(&target) {
            if self.fields.len() >= LOCAL_CAP {
                self.fields.clear();
            }
            self.fields.insert(target, self.local_field(from, target));
        }
        let dir = self.fields[&target][self.local_index(pos)];
        (dir != DIR_NONE).then_some(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{Locomotion, Map, TAG_BUILDING, TAG_TERRAIN, TAG_WALL};

    fn mask(map: &Map) -> CellMask {
        let mut mask = CellMask::default();
        mask.rebuild(map, |tag| crate::map::tag_passable(tag, Locomotion::Land));
        mask
    }

    #[test]
    fn reverse_wave_prefers_shorter_center_distance_then_lower_index() {
        let mask = mask(&Map::open(2, 2));
        let mut graph = Graph::build(&mask);
        graph.zones = [(0, 0), (3, 0), (0, 2), (3, 2), (4, 4)]
            .into_iter()
            .map(|center| Zone {
                center,
                ..Zone::default()
            })
            .collect();
        for (a, b) in [(0, 1), (0, 2), (1, 3), (2, 3)] {
            graph.zones[a].neighbors.insert(b as u32, vec![]);
            graph.zones[b].neighbors.insert(a as u32, vec![]);
        }
        assert_eq!(
            graph.wave(3),
            [(2, 2), (1, 3), (1, 3), (0, 3), (BLOCKED, BLOCKED)]
        );
        graph.zones[2].center = (0, 3);
        assert_eq!(graph.wave(3)[0], (2, 1));
    }

    #[test]
    fn corners_and_horseshoes_use_only_real_passages() {
        let mut map = Map::open(320, 320);
        for y in 0..map.half_height() {
            for x in [299, 300] {
                map.set_tag_both(x, y, TAG_WALL);
            }
        }
        map.set_tag_both(299, 309, 0);
        map.set_tag_both(300, 310, 0);
        let start = map.half_idx(290, 309).unwrap();
        let goal = map.half_idx(310, 310).unwrap();
        let closed = mask(&map);
        let mut graph = Graph::build(&closed);
        assert_eq!(graph.direction(&closed, start, goal), None);
        map.set_tag_both(300, 309, 0);
        let open = mask(&map);
        let mut graph = Graph::build(&open);
        let mut pos = start;
        let mut visited = std::collections::BTreeSet::new();
        while pos != goal {
            assert!(visited.insert(pos));
            let k = graph.direction(&open, pos, goal).unwrap() as usize;
            let (x, y) = ((pos % graph.width) as i32, (pos / graph.width) as i32);
            assert!(step_allowed(&open, x, y, k));
            let (dx, dy) = NB[k];
            let next = map.half_idx(x + dx, y + dy).unwrap();
            let wave = &graph.waves[&graph.labels[goal]];
            let depth = |i: usize| wave[graph.labels[i] as usize].0;
            if graph.labels[pos] != graph.labels[next] {
                assert_eq!(depth(next) + 1, depth(pos));
            }
            pos = next;
        }
        for y in 0..15 {
            for x in 0..15 {
                if y > 1 && (2..13).contains(&x) {
                    map.set_tag_both(x, y, TAG_BUILDING);
                }
            }
        }
        let mask = mask(&map);
        let graph = Graph::build(&mask);
        let center = graph.zones[0].center;
        assert!(mask.get(center.0, center.1));
        assert_eq!(graph.labels[map.half_idx(center.0, center.1).unwrap()], 0);
    }

    #[test]
    fn different_goals_share_a_wave_but_keep_their_own_endpoint() {
        let mut map = Map::open(64, 64);
        for y in 0..64 {
            map.set_tag_both(55, y, TAG_TERRAIN);
        }
        let mask = mask(&map);
        let mut graph = Graph::build(&mask);
        let start = map.half_idx(15, 16).unwrap();
        let a = map.half_idx(90, 90).unwrap();
        let b = map.half_idx(91, 90).unwrap();
        assert_eq!(graph.labels[a], graph.labels[b]);
        assert_eq!(
            graph.direction(&mask, start, a),
            graph.direction(&mask, start, b)
        );
        assert_eq!(graph.waves.len(), 1);
        assert_eq!(graph.direction(&mask, a, b), Some(0));
        assert_eq!(graph.direction(&mask, b, a), Some(1));
    }
}
