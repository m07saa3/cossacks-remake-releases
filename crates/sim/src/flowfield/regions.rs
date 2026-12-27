//! N-P36. Компоненты по маске движения. Диагональ допустима лишь при
//! двух свободных боковых клетках, поэтому для связности хватает осей.
use super::CellMask;

#[cfg(test)]
pub(super) mod routes;

const BLOCKED: u32 = u32::MAX;

#[derive(Clone, Debug)]
pub(super) struct Components {
    labels: Vec<u32>,
}

fn root(parents: &mut [u32], mut id: u32) -> u32 {
    while parents[id as usize] != id {
        let parent = parents[id as usize];
        parents[id as usize] = parents[parent as usize];
        id = parent;
    }
    id
}

impl Components {
    /// Связываем пересекающиеся горизонтальные отрезки соседних строк.
    /// При разбиении на квадраты останавливаем оба обхода на их границе.
    pub(super) fn build(mask: &CellMask, side: i32) -> Self {
        let width = mask.width() as usize;
        let mut labels = vec![BLOCKED; width * mask.height() as usize];
        let mut parents = Vec::new();
        for y in 0..mask.height() {
            let row = y as usize * width;
            let mut x = 0;
            while x < mask.width() {
                if !mask.get(x, y) {
                    x += 1;
                    continue;
                }
                let first = x;
                let end = (x - x % side + side).min(mask.width());
                x += 1;
                while x < end && mask.get(x, y) {
                    x += 1;
                }
                let mut id = BLOCKED;
                if y % side != 0 {
                    let mut prev = BLOCKED;
                    for &above in &labels[row - width + first as usize..row - width + x as usize] {
                        if above == BLOCKED || above == prev {
                            continue;
                        }
                        prev = above;
                        let other = root(&mut parents, above);
                        if id == BLOCKED {
                            id = other;
                        } else if id != other {
                            parents[id.max(other) as usize] = id.min(other);
                            id = id.min(other);
                        }
                    }
                }
                if id == BLOCKED {
                    id = parents.len() as u32;
                    parents.push(id);
                }
                labels[row + first as usize..row + x as usize].fill(id);
            }
        }
        for id in 0..parents.len() {
            parents[id] = root(&mut parents, id as u32);
        }
        for id in &mut labels {
            if *id != BLOCKED {
                *id = parents[*id as usize];
            }
        }
        Self { labels }
    }

    pub(super) fn linked(&self, from: usize, to: usize) -> bool {
        self.labels[from] != BLOCKED && self.labels[from] == self.labels[to]
    }
}
