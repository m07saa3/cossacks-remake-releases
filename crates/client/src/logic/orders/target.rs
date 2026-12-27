//! Общий выбор под мышью для контекстного курсора и обоих событий ПКМ.
use super::{
    can_board, hostile, hover_target, node_targetable, peasant_action, pick,
    selection_can_attack_with_squads, selection_has_peasant, BuildingView, Hover, KillTable,
    NodeView, PeasantAction, PickVisibility, UnitView,
};
use crate::logic::SquadView;
use sim::{BuildingId, Command, NodeId, Target, UnitId};

/// Действие только по победителю. Пустая цель также означает, что победитель
/// есть, но действие по нему недоступно или его точка оказалась вне LOS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WorldTarget {
    #[default]
    None,
    Enemy {
        target: Target,
        can_attack: bool,
    },
    Work(Hover),
    Board(UnitId),
}

impl WorldTarget {
    pub fn attack(self) -> Option<Target> {
        match self {
            Self::Enemy {
                target,
                can_attack: true,
            } => Some(target),
            _ => None,
        }
    }

    pub fn command(self, sel: &[UnitId], buildings: &[BuildingView], side: u8) -> Option<Command> {
        let units = || sel.to_vec();
        match self {
            Self::Enemy {
                target,
                can_attack: true,
            } => Some(Command::Attack {
                units: units(),
                target,
            }),
            Self::Board(target) => Some(Command::Board {
                units: units(),
                target,
            }),
            Self::Work(hover) => {
                if let Some(node) = hover.node {
                    return Some(Command::Gather {
                        units: units(),
                        node,
                    });
                }
                let (target, action) = peasant_action(buildings, hover, side)?;
                Some(match action {
                    PeasantAction::Build => Command::Build {
                        units: units(),
                        target,
                    },
                    PeasantAction::Repair => Command::Repair {
                        units: units(),
                        target,
                    },
                    PeasantAction::GoInside => Command::GoInside {
                        units: units(),
                        target,
                    },
                })
            }
            _ => None,
        }
    }
}

/// control.script:156–273. Сохраняем первый минимум по стабильному обходу.
/// До проверки LOS победителя нельзя переходить к запасному пику по земле.
pub struct WorldPick<'a, V> {
    sel: &'a [UnitId],
    units: &'a [UnitView],
    buildings: &'a [BuildingView],
    nodes: &'a [NodeView],
    teams: &'a [u8],
    side: u8,
    ray: pick::Ray,
    fow: &'a V,
    kill: &'a KillTable,
    peasant: bool,
    squads: &'a [SquadView],
    usages: &'a [i64],
    best: Option<(f32, (f32, f32), WorldTarget)>,
}

impl<'a, V: PickVisibility> WorldPick<'a, V> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        sel: &'a [UnitId],
        units: &'a [UnitView],
        buildings: &'a [BuildingView],
        nodes: &'a [NodeView],
        teams: &'a [u8],
        side: u8,
        ray: pick::Ray,
        fow: &'a V,
        kill: &'a KillTable,
        peasants: &[bool],
        squads: &'a [SquadView],
        usages: &'a [i64],
    ) -> Self {
        Self {
            sel,
            units,
            buildings,
            nodes,
            teams,
            side,
            ray,
            fow,
            kill,
            squads,
            usages,
            peasant: selection_has_peasant(sel, units, peasants),
            best: None,
        }
    }

    fn consider(&mut self, pos: (f32, f32), height: f32, priority: f32, target: WorldTarget) {
        if priority <= 0. {
            return;
        }
        // _misc_GetDistancePos(..., false) берёт именно X и высоту Y
        // (misc.script:663–668). Игровой Z здесь нужен только для LOS.
        let distance = (self.ray.ground.0 - pos.0).hypot(self.ray.ground.1 - height);
        let score = pick::relative_dst(distance, priority);
        if self.best.is_none_or(|(best, ..)| score < best) {
            self.best = Some((score, pos, target));
        }
    }

    fn object(&self, owner: u8, target: Target) -> (f32, WorldTarget) {
        if !hostile(self.teams, self.side, owner) {
            return (1., WorldTarget::None);
        }
        let can_attack = selection_can_attack_with_squads(
            self.sel,
            self.units,
            self.buildings,
            target,
            self.kill,
            self.squads,
        );
        let priority = if can_attack { 7. } else { pick::PRIO_DEFAULT };
        (priority, WorldTarget::Enemy { target, can_attack })
    }

    pub fn units(&mut self, height: impl Fn(f32, f32) -> f32) {
        for u in self.units {
            if !u.alive
                || u.birth
                || u.hidden
                || !u.naval.targetable()
                || !self.fow.shows(u.owner, u.x, u.y)
            {
                continue;
            }
            let (ray, center) = self.ray.in_unit_frame(u);
            if !u.pick_box.hits(ray, center) {
                continue;
            }
            let (priority, mut target) = self.object(u.owner, Target::Unit(u.id));
            if can_board(self.sel, self.units, self.side, u.id) {
                target = WorldTarget::Board(u.id);
            }
            let height = u.naval.surface().unwrap_or_else(|| height(u.x, u.y));
            self.consider((u.x, u.y), height, priority, target);
        }
    }

    pub fn building(&mut self, id: BuildingId, height: f32) {
        let Some(b) = self.buildings.get(id.index as usize) else {
            return;
        };
        if !b.alive || b.id != id || !self.fow.shows(b.owner, b.x, b.y) {
            return;
        }
        let (mut priority, mut target) = self.object(b.owner, Target::Building(b.id));
        let mine = self
            .usages
            .get(b.class as usize)
            .is_none_or(|&usage| usage == sim::building::USAGE_MINE);
        let can_enter = b.absorb_free && (!mine || self.peasant);
        if !b.built && self.peasant {
            priority = 6.;
        } else if b.built && can_enter {
            priority = 5.;
        }
        let needs_work = !b.built || b.hp < b.maxhp;
        if b.owner == self.side && (self.peasant && needs_work || can_enter) {
            target = WorldTarget::Work(Hover {
                building: Some(id),
                node: None,
            });
        }
        self.consider((b.x, b.y), height, priority, target);
    }

    pub fn node(&mut self, id: NodeId, height: f32) {
        let Some(n) = self.nodes.get(id.index as usize) else {
            return;
        };
        if !n.alive || n.id != id || !self.fow.los(n.x, n.y) {
            return;
        }
        let priority = if n.blocked {
            pick::PRIO_DEFAULT
        } else {
            match n.kind {
                1 => 2.,
                0 if n.raised => 3.,
                2 => 4.,
                _ => 0.,
            }
        };
        let target = if self.peasant && node_targetable(self.nodes, id) {
            WorldTarget::Work(Hover {
                node: Some(id),
                building: None,
            })
        } else {
            WorldTarget::None
        };
        self.consider((n.x, n.y), height, priority, target);
    }

    pub fn finish(mut self) -> WorldTarget {
        if self.best.is_none() {
            let fallback = hover_target(self.nodes, self.buildings, None, None, self.ray, self.fow);
            if let Some(id) = fallback.node {
                self.node(id, self.ray.ground.1);
            } else if let Some(id) = fallback.building {
                self.building(id, self.ray.ground.1);
            }
        }
        match self.best {
            Some((_, (x, y), target)) if self.fow.los(x, y) => target,
            _ => WorldTarget::None,
        }
    }
}
