//! Состояние корабля в снимке и выбор приказа при отпускании ПКМ.
use super::UnitView;
use sim::{
    map::{Layer, Locomotion, TAG_BUILDING},
    Command, Map, UnitId,
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Naval {
    #[default]
    Land,
    Ship {
        fishing: bool,
        surface: f32,
    },
    Ferry {
        surface: f32,
        open: bool,
        loaded: bool,
        opening: u16,
        /// Проверка входа для курсора и ПКМ. Бронь учитывается при выдаче приказа.
        boardable: bool,
    },
}

impl Naval {
    pub fn of(map: &Map, class: &sim::UnitClass, unit: &sim::Unit) -> Self {
        if !class.is_water() {
            return Self::Land;
        }
        let surface = map
            .water_surface_at(unit.pos)
            .unwrap_or_else(|| map.height_at(unit.pos))
            .to_num();
        if class.is_transport() {
            Self::Ferry {
                surface,
                open: unit.rally.is_some(),
                loaded: !unit.passengers.is_empty(),
                opening: unit.trap_timer,
                boardable: unit.rally.is_some_and(|rally| {
                    let capacity = i64::from(class.transport) + i64::from(unit.add_transport);
                    (unit.passengers.len() as i64) < capacity
                        && map.tag_at(rally, Layer::Buildings) < TAG_BUILDING
                }),
            }
        } else {
            Self::Ship {
                surface,
                fishing: class.usage == sim::naval::USAGE_FISHER,
            }
        }
    }

    pub fn surface(self) -> Option<f32> {
        match self {
            Self::Land => None,
            Self::Ship { surface, .. } | Self::Ferry { surface, .. } => Some(surface),
        }
    }

    pub fn is_water(self) -> bool {
        self != Self::Land
    }

    pub fn can_unload(self) -> bool {
        matches!(
            self,
            Self::Ferry {
                open: true,
                loaded: true,
                ..
            }
        )
    }
}

/// Одна проверка для кнопки и клавиши U. Отбрасываем устаревшие поколения.
pub fn unload(selected: &[UnitId], units: &[UnitView]) -> Option<Command> {
    let units: Vec<_> = selected
        .iter()
        .copied()
        .filter(|id| {
            units
                .get(id.index as usize)
                .is_some_and(|u| u.id == *id && u.alive && !u.hidden && u.naval.can_unload())
        })
        .collect();
    (!units.is_empty()).then_some(Command::UnloadAll { units })
}

/// Привязка к проходимой воде по полуклеткам. Для парома сдвиг означает
/// швартовку с носом к запрошенной точке (naval.md §6.6).
pub fn water_order(map: &Map, views: &[UnitView], cmd: Command) -> Command {
    let Command::Move {
        units,
        goal,
        attack,
        dir,
    } = cmd
    else {
        return cmd;
    };
    let ship = units.first().and_then(|id| views.get(id.index as usize));
    let Some(ship) = ship.filter(|u| u.naval.is_water() && u.id == units[0]) else {
        return Command::Move {
            units,
            goal,
            attack,
            dir,
        };
    };
    // Радиус подбора места движения в полуклетках (movement.rs:58).
    let free = map
        .nearest_free_loco(goal, 16, Locomotion::Ship)
        .unwrap_or(goal);
    if free != goal && matches!(ship.naval, Naval::Ferry { .. }) {
        Command::Landing {
            units,
            goal: free,
            dir: (goal - free).norm(),
        }
    } else {
        Command::Move {
            units,
            goal: free,
            attack,
            dir,
        }
    }
}
