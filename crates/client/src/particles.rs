//! Графические носители на кадр. Источники — сообщения о фактическом
//! столкновении из каждого отображённого тика и кадр ACL для мгновенных
//! событий. Состояние сугубо клиентское, звук и ГПСЧ World не используются.

mod batch;
mod death_flash;
#[cfg(test)]
mod tests;
mod trails;

use crate::{fow::FowRes, game::Game, projectiles::ProjRes, scene::ReliefRes};
use batch::{Batch, Frame, ShotLayer};
pub(crate) use batch::{RibbonMaterial, Scene};
use bevy::prelude::*;
use client::logic::{
    anim::StrikeHit,
    projectiles::{Artillery, ProjObject},
    worldfx::FxRng,
};
pub(crate) use death_flash::DeathFlash;
use trails::Source;

/// Верхний предел клиента на случай, если накоплено сразу несколько тиков.
/// Число носителей оригинала неизвестно (particles.md §6).
const LIMIT: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Rifle,
    Musket,
    RifleCav,
    RifleKing,
    RifleDrag,
    Blockhouse,
    Tower,
    Cannon,
    Mortar,
    Howitzer,
    Dust,
    Smoke,
    Blast,
    BuildingBlast,
    NavalBlast,
    Grenade,
    Spray,
    Splash,
    Chip,
    Fragment,
    ArrowImpact,
    FireArrowImpact,
    WaterArrowImpact { surface: Option<f32> },
}

impl Kind {
    // particles.md §5, weapon.script:314–391,495–503. Обрабатываем именно
    // play-once потомков. Родитель, летящий снаряд и его звук не дублируют FX.
    fn from_sid(sid: &str) -> Option<Self> {
        Some(match sid {
            "PPOINTTKOR" => Self::Tower,
            "SHOTCANNON" | "SHOTCANNISTER" | "SHOTSHIP" => Self::Cannon,
            "SHOTMORTAR" | "DIMMORT2KOR" => Self::Mortar,
            "SHOTHOWITZER" => Self::Howitzer,
            "SHOTMULTICANNON" => Self::Rifle,
            "PUEXP" | "PUNOEXP" => Self::Blast,
            "PUEXPKOR" | "PUNOEXPKOR" | "PUEXPONSHIP" => Self::NavalBlast,
            "PUEXPBLD" | "PUNOEXPBLD" => Self::BuildingBlast,
            "SMALL2BLD" => Self::Smoke,
            "PUEXPHOWITZER" | "PUEXPHOWITZERBLD" | "PUEXPBUILDINGDEATH" | "PUEXPKORDEATH"
            | "PU4GRE" | "PU4FRAMEGRE" | "PUEXPKORVSKOR" | "PUNOEXPKORVSKOR" => Self::Grenade,
            "SMALL" | "SMALL2" => Self::Dust,
            "VODABUL" => Self::Spray,
            "VODABUL2" => Self::Splash,
            // Random/Random1 в sim::projectile::launch завершаются немедленно.
            // Chip — наш краткий графический акцент, не новая траектория в симе.
            "POINTOTVZRIV" | "POINTOTVZRIVFRAME" => Self::Chip,
            "NUCLMOSKOL" | "debriswood" | "debrisstone" => Self::Fragment,
            _ => return None,
        })
    }

    // Номинальные интервалы sources, particles.md §§4.1,7.1. Три числа
    // в секундах — жизнь главного слоя, вспышки и искр. Размер и смещение
    // из §7.1 — ориентиры для авторских облаков, не копии атласов.
    fn rifle(self) -> bool {
        matches!(
            self,
            Self::Rifle | Self::Musket | Self::RifleCav | Self::RifleKing | Self::RifleDrag
        )
    }

    // unit.script:1544-1644, pfx/fx.tree:63-98 (slot 0 for mounted muskets).
    fn musket(sid: &str, slot: u8) -> Self {
        if slot != 0 {
            return Self::Musket;
        }
        match sid {
            "dragoon" | "dragoonpol" => Self::RifleCav,
            "kingmusketeer" => Self::RifleKing,
            "dragoon18fra" | "dragoon18net" | "dragoon18pie" | "lightcavalry" | "dragoon18"
            | "dragoon18dip" | "lightcavalrydip" => Self::RifleDrag,
            _ => Self::Musket,
        }
    }

    fn musket_offset(self) -> Vec3 {
        match self {
            Self::Rifle => Vec3::new(-0.1, 0.03, 0.25),
            Self::RifleCav => Vec3::new(0.025, 0.33, -0.175),
            Self::RifleKing | Self::RifleDrag => Vec3::new(0.01, 0.375, -0.1),
            _ => Vec3::ZERO,
        }
    }

    fn layers(self) -> Layers {
        match self {
            Self::Rifle | Self::Musket | Self::RifleCav | Self::RifleKing | Self::RifleDrag => {
                Layers::new(1.28, 0.10, 0.24, 1.463, 0.775, 1.0)
            }
            Self::Blockhouse => Layers::new(1.28, 0., 0.24, 1.463, 0., 0.),
            Self::Tower => Layers::new(1.28, 0.40, 0.30, 2.133, 0.575, 0.4),
            Self::Cannon => Layers::new(1.28, 0.40, 0.30, 2.133, 0.575, 0.7),
            Self::Mortar => Layers::new(0.64, 0.40, 0.30, 1.28, 0.20, 0.6),
            Self::Howitzer => Layers::new(0.64, 0.40, 0.30, 1.6, 0.45, 0.9),
            Self::Blast => Layers::new(3.072, 1.2, 0.0, 4.267, 1.75, 0.0),
            Self::NavalBlast => Layers::new(3.072, 0.05, 0.0, 4.267, 1.75, 0.0),
            Self::BuildingBlast => Layers::new(1.792, 0.0, 0.0, 4.267, 1.0, 0.0),
            Self::Grenade => Layers::new(1.792, 0.05, 0.0, 2.56, 1.0, 0.0),
            Self::Smoke => Layers::new(1.792, 0.0, 0.0, 2.56, 1.0, 0.0),
            Self::Dust => Layers::new(1.792, 0.0, 0.0, 1.28, 0.5, 0.0),
            Self::Spray => Layers::new(2.048, 0.0, 0.0, 2.133, 1.6, 0.0),
            Self::Splash => Layers::new(1.024, 0.0, 0.0, 2.133, 1.0, 0.0),
            Self::Chip | Self::Fragment => Layers::new(0.24, 0.0, 0.0, 0.0, 0.05, 0.0),
            Self::ArrowImpact | Self::FireArrowImpact | Self::WaterArrowImpact { .. } => {
                Layers::new(0.24, 0.0, 0.0, 0.14, 0.10, 0.0)
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Layers {
    life: f32,
    flash: f32,
    sparks: f32,
    span: f32,
    height: f32,
    forward: f32,
}
impl Layers {
    fn new(life: f32, flash: f32, sparks: f32, span: f32, height: f32, forward: f32) -> Self {
        Self {
            life,
            flash,
            sparks,
            span,
            height,
            forward,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Emission {
    kind: Kind,
    origin: Vec2,
    heading: Vec2,
    // Fixed world-space muzzle for confirmed shots, including building ports.
    muzzle: Option<Vec3>,
    artillery: Option<Artillery>,
}

impl Emission {
    fn base(self, relief: &ReliefRes) -> Vec3 {
        let at = self.origin;
        let height = match self.kind {
            Kind::WaterArrowImpact { surface: Some(y) } => y,
            _ => relief.y(at.x, at.y),
        };
        Vec3::new(at.x, height, at.y)
    }
}

// weapon.script:1089–1133. Each port carries its own absolute XYZ and
// corrected target. The tower's flying children may use different ports.
fn port_emission(kind: Kind, start: sim::V2, height: sim::Fx, dest: sim::V2) -> Emission {
    let origin = Vec2::new(start.x.to_num(), start.y.to_num());
    let delta = dest - start;
    Emission {
        kind,
        origin,
        heading: Vec2::new(delta.x.to_num(), delta.y.to_num()).normalize_or_zero(),
        muzzle: Some(Vec3::new(origin.x, height.to_num(), origin.y)),
        artillery: None,
    }
}

pub fn snapshot(w: &sim::World) -> Vec<Emission> {
    if w.projectile_impacts.is_empty() && w.blockhouse_shots.is_empty() && w.tower_shots.is_empty()
    {
        return Vec::new();
    }
    // Направление графического облака по живому носителю в той же точке.
    // Sync-список модели создаёт их в одном тике (sim/weapon.rs:1293–1317).
    // Независимый поиск для каждого эмиттера был бы квадратичным на залпе.
    let mut headings = None;
    let mut arrow_sources = std::collections::HashSet::new();
    let ports = w
        .blockhouse_shots
        .iter()
        .map(|shot| port_emission(Kind::Blockhouse, shot.start, shot.height, shot.dest));
    let towers = w
        .tower_shots
        .iter()
        .map(|shot| port_emission(Kind::Tower, shot.start, shot.height, shot.dest));
    let impacts = w.projectile_impacts.iter().filter_map(|event| {
        let sid = w.weapons.get(event.weapon as usize)?.sid.as_str();
        let kind = if matches!(sid, "STRELA" | "OSTRELA") {
            // Each impact identifies its historical parent, even if the slot
            // has already been reused or the projectile was never visible.
            if event
                .source
                .is_some_and(|source| !arrow_sources.insert(source))
            {
                return None;
            }
            if event.media == sim::class::EXPLMEDIA_WATER {
                // doexplode.inc:19–27: контакт с водой поднимается к глади.
                // M4-arrow-visual §6.2: подъём частиц задаёт сам эффект.
                Kind::WaterArrowImpact {
                    surface: w.map.water_surface_at(event.at).map(|y| y.to_num()),
                }
            } else if sid == "OSTRELA" {
                Kind::FireArrowImpact
            } else {
                Kind::ArrowImpact
            }
        } else {
            Kind::from_sid(sid)?
        };
        let origin = Vec2::new(event.at.x.to_num(), event.at.y.to_num());
        let heading = if kind.layers().forward != 0.0 {
            *headings
                .get_or_insert_with(|| {
                    let mut dirs = std::collections::HashMap::new();
                    for p in w
                        .projectiles
                        .iter()
                        .filter(|p| p.alive && p.dest != p.start)
                    {
                        let d = p.dest - p.start;
                        dirs.insert(
                            (p.start.x, p.start.y),
                            Vec2::new(d.x.to_num(), d.y.to_num()).normalize_or_zero(),
                        );
                    }
                    dirs
                })
                .get(&(event.at.x, event.at.y))
                .unwrap_or(&Vec2::ZERO)
        } else {
            Vec2::ZERO
        };
        Some(Emission {
            kind,
            origin,
            heading,
            muzzle: None,
            artillery: match sid {
                "SHOTCANNON" => Some(Artillery::Cannon(0)),
                "SHOTCANNISTER" => Some(Artillery::Cannon(1)),
                "SHOTHOWITZER" => Some(Artillery::Howitzer),
                "SHOTMORTAR" => Some(Artillery::Mortar),
                "SHOTMULTICANNON" => Some(Artillery::Multicannon),
                _ => None,
            },
        })
    });
    ports.chain(towers).chain(impacts).take(LIMIT).collect()
}

pub fn suppress_artillery_emissions(
    events: &mut Vec<Emission>,
    hits: &[StrikeHit],
    world: &sim::World,
) {
    let mut counts = std::collections::HashMap::new();
    for h in hits {
        if let Some(gun) = Artillery::for_hit(world, h) {
            *counts
                .entry((gun, h.x.to_bits(), h.y.to_bits()))
                .or_insert(0usize) += 1;
        }
    }
    events.retain(|e| {
        if let Some(count) = e
            .artillery
            .and_then(|gun| counts.get_mut(&(gun, e.origin.x.to_bits(), e.origin.y.to_bits())))
        {
            if *count > 0 {
                *count -= 1;
                return false;
            }
        }
        true
    });
}

#[derive(Default)]
pub struct Timeline {
    live: std::collections::VecDeque<Emitter>,
    serial: u64,
    elapsed: f64,
    epoch: u64,
}

struct Emitter {
    event: Emission,
    age: f32,
    seed: u64,
    layers: Layers,
    random: EmitterRandom,
    shot: Option<Shot>,
}

// fx.tree:4–60,100–194,444–459. Каждый слой получает отдельный набор
// случайных чисел. В пределах слоя PixelRatio и смещение используют один индекс.
#[derive(Clone, Copy)]
struct Shot {
    smoke_size: Vec2,
    smoke_shift: f32,
    upper_smoke: (f32, f32),
    upper_flash: (f32, f32),
    frames: [Frame; 5],
}

impl Shot {
    // cossacks.exe:0x4a6a5c–0x4a6a69,0x7f5741–0x7f577b. The selected
    // animation stores an integer millisecond interval, rounded to nearest
    // even under the default x87 mode (M4-shot-timing §4).
    fn duration(frames: f32, fps: f32) -> f32 {
        frames * (1000. / fps).round_ties_even() / 1000.
    }

    fn sample(kind: Kind, layers: &mut Layers, rolls: [[f32; 8]; 5]) -> Option<Self> {
        let [smoke, flash, sparks, upper_smoke, upper_flash] = rolls;
        let [_, speed, size, stretch, ..] = smoke;
        let (fps, spread, ratio, variation, width) = match kind {
            Kind::Cannon | Kind::Tower => (100., 25., 120., 5., 1.1),
            Kind::Howitzer => (200., 25., 160., 5., 1.05),
            Kind::Mortar => (200., 25., 200., 5., 1.),
            _ if kind.rifle() || kind == Kind::Blockhouse => (100., 20., 175., 25., 1.),
            _ => return None,
        };
        let size = 2. * size - 1.;
        layers.life = Self::duration(128., fps + spread * (2. * speed - 1.));
        Some(Self {
            smoke_size: Vec2::new(256. * width, 128. * (1. + 0.05 * stretch))
                / (ratio + (variation * size).round()),
            smoke_shift: if kind.rifle() || kind == Kind::Blockhouse {
                0.1 * size
            } else {
                0.
            },
            upper_smoke: (
                // source.pfx:261–294, fx.tree:37–48, cossacks.exe:0x7f4757–0x7f4795.
                // The selected animation starts at 20 ms (50 FPS).
                Self::duration(64., 50. + 50. * upper_smoke[1]),
                256. / (600. + (50. * upper_smoke[2]).round()),
            ),
            upper_flash: (
                Self::duration(1., 4. + 50. * upper_flash[3]),
                128. / (800. + (50. * upper_flash[4]).round()),
            ),
            // U в локальной системе PFX направлена против выстрела.
            // Для искр первый столбец уже у дула, поэтому U идёт по стволу.
            frames: [
                Frame {
                    layer: ShotLayer::Smoke,
                    index: 0,
                    flip: [false, smoke[0] >= 0.5],
                },
                Frame {
                    layer: ShotLayer::Flash,
                    index: (3. * flash[0]).round() as u32,
                    flip: [true, flash[1] >= 0.5],
                },
                Frame {
                    layer: ShotLayer::Sparks,
                    index: 12 * (3. * sparks[0]).round() as u32,
                    flip: [false, sparks[1] >= 0.5],
                },
                Frame {
                    layer: ShotLayer::UpperSmoke,
                    index: 0,
                    flip: [upper_smoke[0] >= 0.5, false],
                },
                Frame {
                    layer: ShotLayer::UpperFlash,
                    index: (3. * upper_flash[0]).round() as u32,
                    flip: [upper_flash[1] >= 0.5, upper_flash[2] >= 0.5],
                },
            ],
        })
    }

    fn positions(self, event: Emission, base: Vec3, d: Vec3, up: Vec3) -> [Vec3; 5] {
        if event.kind == Kind::Blockhouse {
            let port = event.muzzle.unwrap_or(base);
            return [
                port + d * (0.6 + self.smoke_shift),
                Vec3::ZERO,
                port + d * 0.4,
                Vec3::ZERO,
                Vec3::ZERO,
            ];
        }
        let side = Vec3::new(-d.z, 0., d.x);
        if event.kind.rifle() {
            // Локальные оси клиента: (−X,Z,Y). Измеренное дуло заменяет
            // положение вспышки, остальные слои сохраняют свои смещения.
            let local = Vec3::new(0.1, 0.775, -1.) + event.kind.musket_offset();
            let flash = event
                .muzzle
                .unwrap_or(base + side * local.x + up * local.y - d * local.z);
            let extra = match event.kind {
                Kind::Rifle => side * -0.025 + d * 0.25,
                Kind::RifleCav => up * 0.05,
                Kind::RifleDrag => d * 0.05,
                _ => Vec3::ZERO,
            };
            let upper = flash + side * 0.025 - d * 0.8 + extra;
            return [
                flash + d * (0.5 + self.smoke_shift),
                flash,
                flash + d * 0.1,
                upper + up * 0.125,
                upper + up * 0.025,
            ];
        }
        // source.pfx:377–534,538–740,744–941,2344–2501.
        // Для подтверждённой пушки muzzle — точка снаряда, а не вспышки.
        let (height, smoke, flash, sparks) = match event.kind {
            Kind::Cannon => (0.575, 1.3, 0.7, 0.8),
            Kind::Howitzer => (0.45, 1.25, 0.9, 1.),
            Kind::Mortar => (0.2, 0.9, 0.6, 0.65),
            // PPOINTTKOR uses the legacy ship position (weapon.script:510,527).
            Kind::Tower => (0.575, 1., 0.4, 0.5),
            _ => unreachable!(),
        };
        let root = match event.muzzle {
            // SHOTTOWER, source.pfx:2365–2369,2409–2413,2491–2495.
            Some(port) if event.kind == Kind::Tower => port,
            Some(muzzle) => muzzle + up * 0.0125 - d * 0.4,
            None => base + up * height,
        };
        [
            root + d * smoke,
            root + d * flash,
            root + d * sparks,
            Vec3::ZERO,
            Vec3::ZERO,
        ]
    }
}

// The seed and RNG consumption order are identical to the per-frame path.
struct EmitterRandom {
    puffs: [[f32; 3]; 3],
    spark_offsets: [Vec3; 4],
}

impl EmitterRandom {
    fn new(seed: u64) -> Self {
        let mut rng = FxRng::new(seed);
        let puffs = std::array::from_fn(|_| {
            let angle = rng.next_f32() * std::f32::consts::TAU;
            [angle.cos(), rng.next_f32(), angle.sin()]
        });
        let spark_offsets = std::array::from_fn(|_| {
            Vec3::new(
                rng.next_f32() - 0.5,
                rng.next_f32() - 0.5,
                rng.next_f32() - 0.5,
            )
        });
        Self {
            puffs,
            spark_offsets,
        }
    }
}

impl Timeline {
    #[cfg(test)]
    pub(crate) fn attach_probe_muzzle(&mut self, offset: Vec3) {
        for emitter in self
            .live
            .iter_mut()
            .filter(|e| e.event.kind == Kind::Musket)
        {
            let origin = emitter.event.origin;
            emitter.event.muzzle = Some(Vec3::new(origin.x, 0., origin.y) + offset);
        }
    }

    #[cfg(all(test, feature = "frame-series"))]
    pub(crate) fn bench_count(&self) -> usize {
        self.live.len()
    }

    #[cfg(all(test, feature = "frame-series"))]
    pub(crate) fn bench_rifle(&self, visible: impl Fn(Vec3) -> bool) -> usize {
        self.live
            .iter()
            .filter(|e| e.event.kind.rifle() && e.event.muzzle.is_some_and(&visible))
            .count()
    }
    #[cfg(all(test, feature = "frame-series"))]
    pub(crate) fn bench_burst(&mut self, center: Vec2) {
        self.emit_all((0..64).map(|i| Emission {
            kind: Kind::Blast,
            origin: center + Vec2::new((i % 8) as f32 - 3.5, (i / 8) as f32 - 3.5) * 2.,
            heading: Vec2::X,
            muzzle: None,
            artillery: None,
        }));
    }

    pub fn resync(&mut self) {
        *self = Self {
            epoch: self.epoch.wrapping_add(1),
            ..default()
        };
    }
    // Используем снимок выбранного слота в StrikeHit: после смены цели
    // уже может идти другая анимация того же бойца.
    pub fn strike(
        &mut self,
        w: &sim::World,
        h: &StrikeHit,
        interp: &client::logic::interp::Interp,
        displayed_alpha: Option<f32>,
        ground: impl Fn(f32, f32) -> f32,
    ) {
        let mut root = (h.x, h.y);
        let mut yaw = client::logic::interp::spawn_yaw(h.facing);
        if let Some(pos) = displayed_alpha
            .filter(|_| {
                interp.curr.get(h.slot).is_some_and(|u| {
                    u.id == h.id && u.class == h.class && u.strike_seq == h.strike_seq
                })
            })
            .and_then(|alpha| interp.pos(h.slot, alpha))
        {
            root = pos;
            yaw = interp.facing.get(h.slot).copied().unwrap_or(yaw);
        }
        if let Some(gun) = Artillery::for_hit(w, h) {
            let rotation = Quat::from_rotation_y(yaw);
            let direction = rotation * Vec3::NEG_Z;
            let kind = match gun {
                Artillery::Cannon(_) => Kind::Cannon,
                Artillery::Howitzer => Kind::Howitzer,
                Artillery::Mortar => Kind::Mortar,
                Artillery::Multicannon => Kind::Rifle,
            };
            // weapon.script:495-535. Only the standard cannon path stores
            // the ballistic muzzle. Other layers begin at the displayed root.
            let muzzle = matches!(gun, Artillery::Cannon(_)).then(|| {
                Vec3::new(root.0, ground(root.0, root.1), root.1)
                    + rotation * Vec3::from_array(gun.local())
            });
            self.emit_all([Emission {
                kind,
                origin: Vec2::new(root.0, root.1),
                heading: direction.xz(),
                muzzle,
                artillery: None,
            }]);
            return;
        }
        let Some(class) = w.classes.get(h.class as usize) else {
            return;
        };
        let Some(slot) = class.slot(h.weapon_slot) else {
            return;
        };
        if w.weapons
            .get(slot.weapon_type as usize)
            .is_some_and(|wt| wt.sid == "SHOTMUSKET")
        {
            // Фиксируем отображаемую позу только для того же удара.
            // При смене поколения, класса или strike_seq выше остался снимок h.
            let rotation = Quat::from_rotation_y(yaw);
            let kind = Kind::musket(&class.sid, h.weapon_slot);
            // Use a measured model attachment when available, otherwise
            // root + the author position (source.pfx:102-178) and FX offset.
            // Other layers retain their relative author positions.
            let local = h
                .muzzle_local
                .map(Vec3::from_array)
                .unwrap_or(Vec3::new(0.1, 0.775, -1.0) + kind.musket_offset());
            let muzzle = Vec3::new(root.0, ground(root.0, root.1), root.1) + rotation * local;
            let dir = rotation * Vec3::NEG_Z;
            self.emit_all([Emission {
                kind,
                origin: Vec2::new(h.x, h.y),
                heading: Vec2::new(dir.x, dir.z),
                muzzle: Some(muzzle),
                artillery: None,
            }]);
        }
    }
    pub fn emit_all(&mut self, events: impl IntoIterator<Item = Emission>) {
        for event in events {
            if self.live.len() >= LIMIT {
                self.live.pop_front();
            }
            self.serial = self.serial.wrapping_add(1);
            let seed = self.serial;
            let mut layers = event.kind.layers();
            // Случайная частота главного дыма, fx.tree:13–15,105–113,
            // 138–146,171–179,449–457. Источник случайности только клиентский.
            let mut rng = FxRng::new(seed);
            let mut rolls = [[0.; 8]; 5];
            if event.kind.rifle() || event.kind == Kind::Blockhouse {
                for layer in &mut rolls {
                    *layer = std::array::from_fn(|_| rng.next_f32());
                }
            } else {
                // У артиллерии сохраняем прежний порядок выборки дыма.
                rolls[0][1..4].fill_with(|| rng.next_f32());
            }
            let shot = Shot::sample(event.kind, &mut layers, rolls);
            self.live.push_back(Emitter {
                event,
                age: 0.,
                seed,
                layers,
                random: EmitterRandom::new(seed),
                shot,
            });
        }
    }
    pub fn advance(&mut self, dt: f32) {
        self.elapsed += f64::from(dt);
        self.live.retain_mut(|e| {
            e.age += dt;
            e.age < e.layers.life
        });
    }
}

impl Emitter {
    // Эти события в симуляции не имеют живого слота (projectile.rs:269).
    // Для визуального фрагмента используем локальное движение акцента N-C72.
    fn fragment_position(&self, base: Vec3) -> Vec3 {
        let t = self.age / self.layers.life;
        let [cos, _, sin] = self.random.puffs[0];
        base + Vec3::Y * self.layers.height + Vec3::new(cos, 1. - t, sin) * t
    }

    /// Separate procedural impact phases; positions remain local to the event.
    fn paint_impact(&self, b: &mut Batch, base: Vec3) {
        let l = self.layers;
        let t = self.age / l.life;
        let ground = self.event.kind == Kind::Blast;
        let large = ground || self.event.kind == Kind::BuildingBlast;
        let growth = 1.0 - (1.0 - t).powi(3);
        let extent = l.span * (0.22 + 0.78 * growth);
        let lift = l.height * (0.35 + 0.65 * t);
        let fade = (1.0 - t).powi(2);
        for (k, [cos, vertical, sin]) in self.random.puffs.into_iter().enumerate() {
            let offset = Vec3::new(cos, 0.0, sin) * extent * 0.20;
            let dark = ground && k != 0;
            let tint = if dark {
                [0.20, 0.18, 0.16]
            } else if large {
                [0.38, 0.34, 0.29]
            } else {
                [0.50, 0.42, 0.30]
            };
            let height = if dark { lift } else { lift * 0.45 };
            let center = base + offset + Vec3::Y * height * (0.75 + 0.5 * vertical);
            b.puff(
                center,
                Vec2::new(0.86, if large { 0.75 } else { 0.54 }) * extent,
                sin * 0.38 + t * 0.35,
                tint,
                fade * (0.54 - 0.09 * k as f32),
            );
        }
        if ground && self.age < l.flash {
            // A single bright core, mostly gone after the initial tenth of a second.
            let phase = self.age / l.flash;
            let alpha = (1.0 - phase).powi(5);
            b.glint(
                base + Vec3::Y * 0.45,
                l.span * (0.38 + 0.22 * growth),
                alpha,
            );
        }
    }

    fn paint(&self, b: &mut Batch, base: Vec3) {
        let arrow_tint = match self.event.kind {
            Kind::ArrowImpact => Some(([0.68, 0.60, 0.49], 0.60)),
            Kind::FireArrowImpact => Some(([0.92, 0.52, 0.19], 0.65)),
            Kind::WaterArrowImpact { .. } => Some(([0.58, 0.73, 0.80], 0.55)),
            _ => None,
        };
        if let Some((tint, alpha)) = arrow_tint {
            // Author-designed local contact effect (M4-arrow-visual §6.2).
            let t = self.age / self.layers.life;
            // Batch::puff accepts half-extents.
            let size = Vec2::splat((0.06 + 0.10 * t) * 0.5);
            for [cos, vertical, sin] in self.random.puffs {
                let offset = Vec3::new(cos * 0.14 * t, 0.03 + 0.10 * t * vertical, sin * 0.14 * t);
                b.puff(base + offset, size, sin, tint, alpha * (1.0 - t).powi(2));
            }
            return;
        }
        if matches!(
            self.event.kind,
            Kind::Blast | Kind::BuildingBlast | Kind::Dust | Kind::Smoke
        ) {
            self.paint_impact(b, base);
            return;
        }
        let Self {
            age,
            layers: l,
            event,
            ..
        } = *self;
        let t = age / l.life;
        let f = event.heading;
        let horizontal = Vec3::new(f.x, 0., f.y);
        // У двух эффектов наклоняется вся локальная система (fx.tree:133,166).
        let (d, up) = if matches!(event.kind, Kind::Mortar | Kind::Howitzer) {
            let (s, c) = 50_f32.to_radians().sin_cos();
            (horizontal * c + Vec3::Y * s, Vec3::Y * c - horizontal * s)
        } else {
            (horizontal, Vec3::Y)
        };
        if matches!(event.kind, Kind::Chip | Kind::Fragment) {
            b.glint(self.fragment_position(base), 0.095, 0.78 * (1. - t));
            return;
        }
        let tint = match event.kind {
            Kind::Spray | Kind::Splash => [0.58, 0.79, 0.91],
            Kind::Dust => [0.36, 0.23, 0.115],
            Kind::NavalBlast | Kind::Grenade => [0.16, 0.13, 0.12],
            _ => [0.51, 0.50, 0.48],
        };
        if let Some(shot) = self
            .shot
            .filter(|_| event.kind.rifle() || event.kind == Kind::Blockhouse)
        {
            let [smoke, flash, sparks, upper_smoke, upper_flash] =
                shot.positions(event, base, d, up);
            let axes = b.shot_axes(d);
            // M4-shot-timing §4. Один прямоугольник на слой, размеры полные.
            // Движение внутри спрайта, опорная точка неподвижна после выстрела.
            let opacity = (1. - age / 1.5).max(0.).powf(1.5);
            let [mut smoke_frame, flash_frame, mut spark_frame, mut upper_frame, lock_frame] =
                shot.frames;
            smoke_frame.index = ((age * 128. / l.life) as u32).min(127);
            b.shot(smoke_frame, smoke, axes, shot.smoke_size, opacity);
            if age < l.sparks {
                spark_frame.index += ((age * 50.) as u32).min(11);
                let size = Vec2::new(170., 128.) / 180.;
                let center = if event.kind == Kind::Blockhouse {
                    sparks
                } else {
                    // Начало первого штриха в 4 пикселях от края DDS.
                    flash + axes.0 * (size.x - 2. * 4. / 180.)
                };
                b.shot(spark_frame, center, axes, size, 1.);
            }
            if event.kind == Kind::Blockhouse {
                return;
            }
            // M4-shot-timing §6: отдаём искрам первый кадр, затем 100 мс
            // огня. При пропуске кадров возраст остальных слоёв не меняется.
            const FIRST_SPARK: f32 = 1. / 50.;
            if (FIRST_SPARK..0.12).contains(&age) {
                b.shot(
                    flash_frame,
                    flash + d * 0.10,
                    axes,
                    Vec2::new(256., 128.) / 350.,
                    1.,
                );
            }
            let (life, width) = shot.upper_flash;
            if (FIRST_SPARK..FIRST_SPARK + life).contains(&age) {
                b.shot(lock_frame, upper_flash, axes, Vec2::splat(width), 1.);
            }
            let (life, width) = shot.upper_smoke;
            if age < life {
                upper_frame.index = ((age * 64. / life) as u32).min(63);
                b.shot(
                    upper_frame,
                    upper_smoke,
                    b.shot_axes(Vec3::ZERO),
                    Vec2::splat(width),
                    0.8 * opacity,
                );
            }
            return;
        }
        // Три лопасти с общей фазой и разным сносом. Распад — по жизни
        // главного слоя. Первый кадр вспышки не зависит от частоты рендера.
        let [smoke, flash, sparks, _, _] = self.shot.map_or_else(
            || {
                let p = base + up * l.height + d * l.forward;
                [p + d * (l.span * 0.12), p, p, Vec3::ZERO, Vec3::ZERO]
            },
            |shot| shot.positions(event, base, d, up),
        );
        let size = self
            .shot
            .map_or(Vec2::new(0.86, 0.68) * l.span, |shot| shot.smoke_size);
        let extent = size.x * (0.24 + 0.76 * t.sqrt());
        let center = smoke + (Vec3::Y * 0.39 + d * 0.24) * (t * size.x);
        for (k, [cos, vertical, sin]) in self.random.puffs.into_iter().enumerate() {
            let offset = Vec3::new(cos, vertical - 0.5, sin);
            let mut size = size * (0.24 + 0.76 * t.sqrt());
            if matches!(event.kind, Kind::Spray | Kind::Splash) {
                size.y *= 2.6;
            }
            b.puff(
                center + offset * (extent * 0.23 * t),
                size,
                sin * 0.38 + t * 0.35,
                tint,
                (1. - t) * (0.54 - 0.09 * k as f32),
            );
        }
        if age < l.flash {
            let a = 1. - age / l.flash;
            b.glint(flash, l.span * 0.62 * a + 0.12, a);
        }
        if age < l.sparks {
            let v = age / l.sparks;
            for offset in self.random.spark_offsets {
                let dir = d + offset;
                b.glint(sparks + dir * v * 0.7, 0.06, 1. - v);
            }
        }
        if matches!(event.kind, Kind::NavalBlast | Kind::Grenade) && t < 0.38 {
            let a = 1. - t / 0.38;
            b.glint(center, extent * 1.4, a * a);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn sync(
    game: Res<Game>,
    flashes: Query<(Entity, &DeathFlash)>,
    relief: Res<ReliefRes>,
    fow: Res<FowRes>,
    debris: Option<Res<crate::worldfx::WorldFxRes>>,
    camera: Query<(&Transform, &Projection), With<Camera3d>>,
    mut commands: Commands,
    mut res: ResMut<ProjRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut ribbons: ResMut<Assets<RibbonMaterial>>,
    mut images: ResMut<Assets<Image>>,
    game_dir: Option<Res<crate::GameDirRes>>,
) {
    let now = game.world_time;
    for (entity, flash) in &flashes {
        if flash.finished(now) {
            commands.entity(entity).despawn();
        }
    }
    let Ok((cam, proj)) = camera.single() else {
        return;
    };
    let dst = &mut res.particles;
    if !dst.primed {
        if let Some(dir) = game_dir.as_ref().and_then(|res| res.0.as_deref()) {
            dst.load_shots(dir, &mut images);
        }
    }
    dst.trails.begin(&game.particles);
    #[cfg(all(test, feature = "frame-series"))]
    {
        dst.bench_ns = [0; 3];
        dst.bench_quads = [0; 4];
    }
    if game.particles.live.is_empty()
        && flashes.is_empty()
        && game.projs.curr.is_empty()
        && dst.empty()
        && debris.as_ref().is_none_or(|d| {
            d.chunk_positions().next().is_none() && d.dust_positions().next().is_none()
        })
    {
        if !dst.primed {
            // Первый залп не должен ждать компиляции прозрачных пайплайнов.
            // На следующем sync штатный upload удалит пустые слои.
            dst.upload(
                Scene::prime_batch(cam),
                &mut commands,
                &mut meshes,
                &mut materials,
                &mut ribbons,
                &mut images,
            );
        }
        return;
    }
    let mut b = Batch::new(cam);
    let clip = proj.get_clip_from_view() * cam.to_matrix().inverse();
    let visible = |p: Vec3| {
        let v = clip * p.extend(1.);
        v.w > 0. && v.x.abs() <= v.w * 1.3 && v.y.abs() <= v.w * 1.3 && fow.shows_world(p.x, p.z)
    };
    for (_, flash) in &flashes {
        let at = flash.origin;
        let p = Vec3::new(at.x, relief.y(at.x, at.y), at.y);
        if visible(p) {
            flash.paint(&mut b, p, now);
        }
    }
    if let Some(debris) = debris {
        for (entity, pos, age) in debris.dust_positions() {
            if visible(pos) {
                let kind = Kind::Dust;
                let seed = entity.to_bits();
                let emitter = Emitter {
                    event: Emission {
                        kind,
                        origin: pos.xz(),
                        heading: Vec2::X,
                        muzzle: None,
                        artillery: None,
                    },
                    age,
                    seed,
                    layers: kind.layers(),
                    random: EmitterRandom::new(seed),
                    shot: None,
                };
                emitter.paint_impact(&mut b, pos);
            }
        }
        for (entity, pos) in debris.chunk_positions() {
            let key = Source::Chunk(entity);
            if visible(pos) {
                dst.trails.fragment(key, pos);
            } else {
                dst.trails.hide(key);
            }
        }
    }
    #[cfg(all(test, feature = "frame-series"))]
    let measured = std::time::Instant::now();
    let paint_span = crate::perfprobe::span("particles paint");
    for e in &game.particles.live {
        let base = e.event.base(&relief);
        if e.event.kind == Kind::Fragment {
            let pos = e.fragment_position(base);
            let key = Source::Decoration(e.seed);
            if !visible(pos) || !visible(base) {
                dst.trails.hide(key);
                continue;
            }
            dst.trails.fragment(key, pos);
        }
        if visible(base) && e.event.muzzle.is_none_or(visible) {
            e.paint(&mut b, base);
        }
    }
    drop(paint_span);
    #[cfg(all(test, feature = "frame-series"))]
    let measured = {
        dst.bench_ns[0] = measured.elapsed().as_nanos();
        std::time::Instant::now()
    };
    let trails_span = crate::perfprobe::span("particles trails");
    // Невидимая геометрия point получает графическую метку на весь срок
    // живого поколения. N-C147 уже уточняет фактический конец полёта.
    for (i, p) in game.projs.curr.iter().enumerate() {
        if p.alive && (p.obj == ProjObject::Point || p.trail.is_some()) {
            if let Some(s) = game.projs.sample(i, game.alpha) {
                let at = Vec3::from_array(s.pos);
                let key = Source::Slot(i, p.generation);
                if !visible(at) || !fow.shows_world(s.base_pos[0], s.base_pos[2]) {
                    dst.trails.hide(key);
                    continue;
                }
                if let Some(kind) = p.trail {
                    dst.trails.observe(key, kind, at);
                }
                if p.obj == ProjObject::Point {
                    b.glint(at, 0.115, 0.9);
                }
            }
        }
    }
    dst.trails.paint(&mut b, visible);
    drop(trails_span);
    #[cfg(all(test, feature = "frame-series"))]
    let measured = {
        dst.bench_ns[1] = measured.elapsed().as_nanos();
        std::time::Instant::now()
    };
    let _upload = crate::perfprobe::span("particles upload");
    dst.upload(
        b,
        &mut commands,
        &mut meshes,
        &mut materials,
        &mut ribbons,
        &mut images,
    );
    #[cfg(all(test, feature = "frame-series"))]
    {
        dst.bench_ns[2] = measured.elapsed().as_nanos();
    }
}
