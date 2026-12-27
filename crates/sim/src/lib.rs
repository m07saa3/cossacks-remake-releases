//! Детерминированное ядро симуляции.
//!
//! Железные правила (см. CLAUDE.md): никаких float, никакого времени/IO/rand,
//! никаких HashMap в состоянии, всё состояние — в [`World`] и в снапшоте.
//! Порядок систем тика и контракты M1 — docs/design/m1-core.md.

pub mod access;
pub mod ai;
pub mod ai_eco;
pub mod ai_trade;
pub mod ai_upg;
pub mod ally_trade;
pub mod army;
pub mod birth;
pub mod building;
pub mod building_combat;
pub mod cadence;
pub mod capture;
pub(crate) mod cellmask;
pub mod class;
pub mod classgen;
pub(crate) mod collide;
pub(crate) mod combat;
pub mod command;
pub mod construction;
pub(crate) mod corridor;
pub mod decor;
pub mod demolish;
pub mod economy;
pub mod field;
mod fishing;
pub mod flowfield;
pub mod formation;
pub(crate) mod friendlyfire;
pub mod fx;
pub(crate) mod grid;
pub mod guard;
pub(crate) mod impact;
pub mod map;
pub mod mapfix;
pub mod market;
pub mod mine;
pub(crate) mod movement;
pub mod naval;
pub mod orders;
pub mod peacetime;
pub mod player;
pub mod population;
pub mod production;
pub mod projectile;
pub mod rally;
pub(crate) mod ray;
pub mod replay;
pub mod rng;
pub mod rotate;
pub mod ruins;
pub mod saveload;
pub mod scenario;
pub mod season;
pub mod snapshot;
pub mod squad;
pub mod start;
pub mod stats;
mod terrain_fire;
pub mod territory;
pub mod topology;
pub mod transport;
pub mod treasury;
pub mod upgrade;
pub mod upkeep;
pub mod victory;
pub mod wall;
pub mod weapon;
pub mod world;
pub mod zones;

/// Справочник наций (ростер, палитра редактора, производство, доступность) —
/// статические данные из скриптов оригинала, не часть [`World`]: они одинаковы
/// у всех узлов и в ходе матча не меняются. Реэкспорт, чтобы потребителям ядра
/// не заводить отдельную зависимость на `data`.
pub use data::nation;

/// Наборы стартовой расстановки в сыром виде (`startingsettings.cfg`) — тем
/// же реэкспортом, что и справочник наций: потребителю ядра не нужна отдельная
/// зависимость на `data`, чтобы собрать партию. Смысловая часть — [`start`].
pub use data::starting;

pub use access::{Access, Requirement};
pub use building::{Building, BuildingClass, BuildingId, Footprint, PlaceError};
pub use class::{UnitClass, WeaponClass, NUM_RESOURCES};
pub use combat::range::STAND_FULL;
pub use command::{Command, OrderRequest};
pub use economy::{Carry, GatherPhase, ResourceNode};
pub use field::{Field, FieldState};
pub use formation::FormationKind;
pub use fx::{Fx, V2};
pub use map::Map;
pub use market::{Economy, ResourcePrice, TradeError, TradePlan};
pub use player::PlayerState;
pub use production::{ProduceEntry, ProduceOrder};
pub use projectile::Projectile;
pub use replay::Replay;
pub use ruins::Ruin;
pub use squad::Squad;
pub use start::{MapOptions, MatchStart, StartSet};
pub use stats::Statistics;
pub use territory::Territory;
pub use upgrade::{UpgradeDef, UpgradeOrder};
pub use victory::Victory;
pub use wall::{WallCell, WallCluster};
pub use weapon::{Propagation, WeaponType};
pub use world::{
    MatchStage, NodeId, Order, Phase, Stance, Target, Unit, UnitId, World, MAX_PLAYERS,
};

/// Тиков симуляции в секунду (реальное время — забота клиента/сервера, не ядра).
pub const TICK_RATE: u32 = 20;
