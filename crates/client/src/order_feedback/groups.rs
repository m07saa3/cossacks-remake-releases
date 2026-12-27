//! Нажатие задаёт одну опорную точку жеста. Для смешанного выделения
//! каждая маска и группа вольных должны получить собственную цель.
//! Расчёт общий для отрисовки и отпускания ПКМ (order-feedback.md §10).

use super::{ofb, Press, Shape, MARK_DIAMETER, MAX_SLOTS};
use crate::game::Game;
use bevy::math::Vec2;
use client::logic::{orders, SquadView, UnitView};
use sim::{Command, Fx, UnitId, V2};
use std::collections::{BTreeMap, BTreeSet};

type Point = (f32, f32);

#[derive(Default)]
struct Group<'a> {
    squad: Option<&'a SquadView>,
    members: Vec<UnitId>,
    radius: f32,
    pos: Vec2,
    front: Vec2,
    size: Vec2,
    goal: Vec2,
    dir: Vec2,
}

/// Координаты кисти до визуального продолжения шага. Обращаемся только
/// к выбранным слотам и участникам маски, без копии всей армии.
#[derive(Clone, Copy)]
pub(crate) struct BrushUnits<'a> {
    units: &'a [UnitView],
    game: Option<&'a Game>,
}

impl<'a> From<&'a Game> for BrushUnits<'a> {
    fn from(game: &'a Game) -> Self {
        Self {
            units: &game.units,
            game: Some(game),
        }
    }
}

#[cfg(test)]
impl<'a> From<&'a Vec<UnitView>> for BrushUnits<'a> {
    fn from(units: &'a Vec<UnitView>) -> Self {
        Self { units, game: None }
    }
}

impl BrushUnits<'_> {
    fn live(self, id: UnitId) -> Option<UnitView> {
        let mut unit = *self
            .units
            .get(id.index as usize)
            .filter(|u| u.alive && u.id == id)?;
        if let Some(game) = self.game {
            (unit.x, unit.y) = game.interp.unpredicted(&unit, game.alpha);
        }
        Some(unit)
    }
}

impl Press {
    fn groups<'a>(
        self,
        selected: &[UnitId],
        units: BrushUnits<'_>,
        squads: &'a [SquadView],
        cursor: Point,
    ) -> Vec<Group<'a>> {
        let mut by_squad = BTreeMap::new();
        let mut seen = BTreeSet::new();
        for &id in selected {
            let Some(u) = units.live(id) else { continue };
            if !seen.insert(id) {
                continue;
            }
            let g: &mut Group = by_squad.entry(u.squad).or_default();
            g.members.push(id);
            g.radius = g.radius.max(u.radius);
            g.pos += Vec2::new(u.x, u.y);
            g.front += Vec2::from(u.facing);
        }
        let target = Vec2::from(self.at);
        let mut groups = Vec::with_capacity(by_squad.len());
        for (key, mut g) in by_squad {
            let (cols, rows) = if let Some(idx) = key {
                let Some(s) = squads.get(idx as usize).filter(|s| s.alive) else {
                    continue;
                };
                g.squad = Some(s);
                g.front = Vec2::from(s.dir);
                let def = &sim::formation::CATALOG[s.formation as usize];
                (def.width(), def.height())
            } else {
                g.members.reverse(); // player.script:754–786
                sim::formation::group_cols_rows(g.members.len() as u32)
            };
            g.pos /= g.members.len() as f32;
            g.size = Vec2::new(cols as f32, rows as f32) * ofb::grid_step(g.radius, key.is_some());
            g.goal = target;
            groups.push(g);
        }
        // В release cursor_world уже ограничил луч. Для предпросмотра
        // cursor_ground может попасть за карту, применяем те же границы.
        let bounds = Vec2::from(self.map_size);
        let cursor = Vec2::from(cursor).clamp(Vec2::ZERO, bounds);
        let Some(dir) = gesture_direction(&groups, target, cursor) else {
            return Vec::new();
        };
        if let [single] = groups.as_mut_slice() {
            // Ctrl запоминается при нажатии и фиксирует только отряд
            // (single-brush.md §2.4). Вольные поворачиваются и с Ctrl.
            single.dir = if self.dir_lock && single.squad.is_some() {
                self.locked_front
                    .map(Vec2::from)
                    .unwrap_or(single.front)
                    .normalize_or(dir)
            } else {
                dir
            };
        } else {
            for g in &mut groups {
                g.front = g.front.normalize_or(dir);
                g.dir = dir;
            }
            arrange(&mut groups, target, dir, self.dir_lock);
            // sim::Map::clamp исключает правую и нижнюю границы. Берём
            // ближайшие внутренние f32, чтобы ядро не сдвигало точку кисти.
            let max = Vec2::new(bounds.x.next_down(), bounds.y.next_down()).max(Vec2::ZERO);
            for g in &mut groups {
                g.goal = g.goal.clamp(Vec2::ZERO, max);
            }
        }
        groups
    }

    pub(super) fn shapes<'a>(
        self,
        selected: &[UnitId],
        units: impl Into<BrushUnits<'a>>,
        squads: &[SquadView],
        cursor: Point,
    ) -> Vec<Shape> {
        let units = units.into();
        let mut remaining = MAX_SLOTS;
        self.groups(selected, units, squads, cursor)
            .into_iter()
            .filter_map(|g| {
                let center = g.goal.into();
                let dir = g.dir.into();
                let mut grid = if let Some(s) = g.squad {
                    ofb::squad_grid(s, center, dir, |id| units.live(id).map(|u| (u.x, u.y)))
                } else {
                    ofb::loose_grid(g.members.len())
                };
                if grid.cells.is_empty() {
                    return None;
                }
                grid.cells.truncate(remaining);
                remaining -= grid.cells.len();
                let pitch = ofb::pitch_px(g.radius, g.squad.is_some());
                let prev = ofb::preview(&grid, pitch, center, dir);
                Some(Shape {
                    prev,
                    mark: g.radius * MARK_DIAMETER,
                    attack: self.attack,
                })
            })
            .collect()
    }

    /// Ветка ПКМ по объекту возвращает ровно одну исходную команду.
    /// Shift применяется после разбиения, ко всем группам.
    pub(crate) fn commands<'a>(
        self,
        mut cmd: Command,
        units: impl Into<BrushUnits<'a>>,
        squads: &[SquadView],
        cursor: Point,
        shift: bool,
    ) -> Vec<Command> {
        let wrap = |cmd| if shift { orders::queued(cmd) } else { cmd };
        let Command::Move {
            units: ref selected,
            attack,
            ref mut dir,
            ..
        } = cmd
        else {
            return vec![wrap(cmd)];
        };
        let groups = self.groups(selected, units.into(), squads, cursor);
        let fixed = |p: Vec2| V2::new(Fx::from_num(p.x), Fx::from_num(p.y));
        if let [single] = groups.as_slice() {
            // Сохраняем цель и порядок исходного выделения. Нулевой dir
            // заставил бы World::order_front заново выбрать угол к цели.
            *dir = fixed(single.dir);
            return vec![wrap(cmd)];
        }
        groups
            .into_iter()
            .map(|g| {
                wrap(Command::Move {
                    units: g.members,
                    goal: fixed(g.goal),
                    dir: fixed(g.dir),
                    attack,
                })
            })
            .collect()
    }
}

// 0x7a1db2–0x7a1dcc, 0x7a1e3d–0x7a1e44, 0x7a1e99–0x7a1f6f.
// Точка для короткого ПКМ усредняется по отрядам, без поправки на глубину.
// Поля +48h в снимке нет, приближаем его центром живых участников отряда.
fn gesture_direction(groups: &[Group], target: Vec2, cursor: Vec2) -> Option<Vec2> {
    if groups.is_empty() {
        return None;
    }
    let mut center = Vec2::ZERO;
    let mut count = 0;
    for g in groups
        .iter()
        .filter(|g| groups.len() == 1 || g.squad.is_some())
    {
        center += g.pos;
        count += 1;
    }
    ofb::front_dir(target.into(), cursor.into(), (center / count as f32).into()).map(Vec2::from)
}

// Сохраняем смещения только у согласованных групп. Вольные участвуют
// в проверке углов и совпадения центров, но не соединяют два отряда.
fn coherent(groups: &[Group]) -> bool {
    let limit = 20_f32.to_radians().cos();
    for (i, a) in groups.iter().enumerate() {
        for b in &groups[..i] {
            if a.front.dot(b.front) < limit || a.pos.distance_squared(b.pos) < 1e-12 {
                return false;
            }
        }
    }
    let mut left: Vec<_> = groups
        .iter()
        .filter(|g| g.squad.is_some())
        .map(|g| g.pos)
        .collect();
    let mut todo = vec![left.pop().expect("смешанная кисть содержит отряд")];
    while let Some(p) = todo.pop() {
        left.retain(|&q| {
            if p.distance_squared(q) < 20. * 20. {
                todo.push(q);
                false
            } else {
                true
            }
        });
    }
    left.is_empty()
}

// AlignPosition: точка группы лежит на передней кромке, для поворота
// системы отсчёта её сдвигаем к середине маски (0x7a1170–0x7a11a7).
fn arrange(groups: &mut [Group], target: Vec2, dir: Vec2, locked: bool) {
    let mut center = Vec2::ZERO;
    let mut front = Vec2::ZERO;
    let mut count = 0;
    for g in groups.iter().filter(|g| g.squad.is_some()) {
        center += g.pos - g.front * (g.size.y * 0.5);
        front += g.front;
        count += 1;
    }
    center /= count as f32;
    let front = front.normalize_or(dir);
    if !coherent(groups) {
        rows(groups, front, target, dir);
        return;
    }
    // 0x7a1433–59, 0x7a1694–0x7a1796. Ctrl сохраняет смещение
    // отряда, но не отменяет смену знака поправки на половину глубины.
    let turn = Vec2::new(front.dot(dir), front.perp_dot(dir));
    let sign = if turn.x < 0. { -1. } else { 1. };
    for g in groups {
        let half = g.size.y * 0.5;
        let offset = if g.squad.is_some() {
            let delta = g.pos - g.front * half - center;
            if locked {
                g.dir = g.front;
                delta
            } else {
                g.dir = turn.rotate(g.front).normalize_or(dir);
                sign * turn.rotate(delta)
            }
        } else {
            if locked {
                g.dir = front;
            }
            Vec2::ZERO
        };
        g.goal = target + offset + sign * g.dir * half;
    }
}

// 0x7a182c: сортируем индексы, чтобы порядок отправки оставался прежним.
fn rows(groups: &mut [Group], front: Vec2, mut target: Vec2, dir: Vec2) {
    let mut order: Vec<_> = (0..groups.len()).collect();
    let projection = |i: usize| groups[i].pos.dot(-front.perp());
    for i in 0..order.len() {
        for j in i + 1..order.len() {
            if projection(order[i]) > projection(order[j]) {
                order.swap(i, j);
            }
        }
    }
    while !order.is_empty() {
        let mid = (order.len() - 1) / 2;
        let center = &mut groups[order[mid]];
        center.goal = target;
        let mut depth = center.size.y;
        let start = center.size.x * 0.5 + 1.;
        let mut range = mid..mid + 1;
        for side in [-1, 1] {
            let mut edge = start;
            let mut index = mid;
            while let Some(next) = index.checked_add_signed(side).filter(|&i| i < order.len()) {
                let g = &mut groups[order[next]];
                if edge + g.size.x > 20. {
                    break;
                }
                g.goal = target - dir.perp() * (side as f32) * (edge + g.size.x * 0.5);
                depth = depth.max(g.size.y);
                edge += g.size.x + 1.;
                index = next;
                range.start = range.start.min(next);
                range.end = range.end.max(next + 1);
            }
        }
        order.drain(range);
        target -= dir * (depth + 1.);
    }
}

#[cfg(test)]
mod tests;

#[test]
fn pacing_brush_uses_confirmed_center_for_preview_and_release() {
    use sim::{scenario, Map, World};
    let mut world = World::new(17, Map::open(64, 64), scenario::m1_classes());
    let id = world.spawn(0, 0, Map::tile_center(8, 8));
    world.spawn(1, 0, Map::tile_center(40, 40));
    world.start_match(&[0, 1]);
    let order = Command::Move {
        units: vec![id],
        goal: Map::tile_center(40, 8),
        attack: false,
        dir: V2::new(Fx::ONE, Fx::ZERO),
    };
    world.step(&[order]);
    let mut game = Game::new();
    game.alpha = 1.0;
    game.units = client::logic::view_units(&world);
    game.units[0].walking = true;
    game.units[0].x = 8.1;
    game.interp.resync(game.units.clone());
    game.units[0].x = 8.5;
    game.interp.push_paced(game.units.clone(), Some(&world));
    let at = (9.3, 8.5);
    let press = Press {
        at,
        ray: client::logic::pick::Ray::vertical(at),
        map_size: (64.0, 64.0),
        use_stretch_radius: false,
        attack: false,
        dir_lock: false,
        locked_front: None,
    };
    let cmd = Command::Move {
        units: vec![id],
        goal: V2::new(Fx::from_num(at.0), Fx::from_num(at.1)),
        attack: false,
        dir: V2::new(Fx::ZERO, Fx::ZERO),
    };
    let preview = |g: &Game| press.shapes(&[id], g, &[], at)[0].prev.dir;
    let issue = |g: &Game| press.commands(cmd.clone(), g, &[], at, false);
    let expected = issue(&game);
    assert_eq!(preview(&game), (1.0, 0.0));
    assert!(
        matches!(&expected[..], [Command::Move { dir, .. }] if *dir == V2::new(Fx::ONE, Fx::ZERO))
    );
    game.interp
        .continue_walk(Some(&world), None, Some(0), 3.0, 1.0, 0.4);
    game.units[0].x = game.interp.pos(0, 1.0).unwrap().0;
    assert!(game.units[0].x > at.0);
    assert_eq!(preview(&game), (1.0, 0.0));
    assert_eq!(issue(&game), expected);
}
