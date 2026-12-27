//! Снаряды в полёте и урон при взрыве (`sim.projectiles`).
//!
//! Спека — `docs/spec/projectiles.md`, разбор решений — `docs/design/ya2-damage.md`.
//!
//! Три факта оригинала, на которых держится вся модель:
//!
//! 1. **Снаряд летит в ТОЧКУ, а не за целью.** `TProj.trg` ставится лишь для
//!    оружия с `buseownerdamage` по зданию (`onaclanimationreachedattack.inc:
//!    100-103`), у башни — никогда (`building.inc/ontagstates.inc:398`, `434`).
//!    Цель ушла — снаряд всё равно прилетит в зафиксированную точку и там
//!    раздаст урон по площади.
//! 2. **Промах — эмерджентное свойство**: вероятности попадания в скриптах нет
//!    вовсе, есть разброс точки прицеливания `_weapon_CalcShotDispertion`
//!    (`weapon.script:627-646`) и радиус урона по площади.
//! 3. **Урон по площади НИКОГДА не задевает здания** (`miscext2.script:589`) и
//!    бьёт своих наравне с чужими — фильтра по владельцу в
//!    `_misc_DoRoundDamage` нет.
//!
//! Место в тике: `projectile::run` идёт СРАЗУ ЗА `combat::attack`, потому что
//! выстрел этого тика уже мог создать снаряд с нулевым временем полёта
//! (картечь в упор), и потому что смерти от взрывов должны попасть в ту же
//! фазу смертей, что и смерти от рукопашной.

use crate::building::BuildingId;
use crate::building_combat::tower::Volley;
use crate::class::KIND_ARROW;
use crate::fx::{Fx, V2};
use crate::weapon::{self, Propagation};
use crate::world::{Target, UnitId, World};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Факт разрыва с определённой средой (`doexplode.inc:112-118`).
/// Хранится до начала следующего тика, в том числе при загрузке снимка.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectileImpact {
    /// Слот и поколение снаряда перед удалением. У мгновенных разрывов слота нет.
    pub source: Option<(u32, u32)>,
    /// Индекс в [`World::weapons`].
    pub weapon: u16,
    /// Фактическая точка, включая раннее пересечение с телом.
    pub at: V2,
    /// Итоговая среда после обработки урона (`doexplode.inc:83,91-111`).
    pub media: u8,
    /// Тег карты перед нанесением урона (`doexplode.inc:30`).
    pub collision_tag: u8,
}

/// Снаряд в полёте — часть состояния мира (снапшот и state-hash).
///
/// Высоты концов фиксируются при выпуске. Дуга по модели WeaponType
/// проверяется на каждом шаге и используется клиентом (M4-ridge-fire §4.2).
///
/// **«Где» — это НЕ всегда `dest`.** Снаряд с конечным временем жизни
/// (`Life::Ticks`, `time > 0` у оригинала, `weapon.script:984-985`)
/// взрывается там, где его застало событие: `doexplode.inc` берёт
/// собственную позицию снаряда, а не `TProj.dx,dy,dz`. Картечь башни
/// `PUSSTRELA` живёт 3 кадра при 12 тайлах/с и до цели на десяти тайлах не
/// долетает никогда — она рвётся в полутора тайлах от ствола. Точку взрыва
/// считает [`crate::weapon::WeaponType::burst_point`], и по ней же клиент
/// обязан обрывать полёт.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Projectile {
    pub generation: u32,
    pub alive: bool,
    /// Индекс типа в [`World::weapons`].
    pub weapon: u16,
    /// Стрелок: `TProj.owner`. `None` — стрелок уже погиб; урон тогда идёт по
    /// ветке «ничей» (`miscext2.script:502-507`).
    pub owner: Option<Target>,
    /// `TProj.ownerpl` — владелец стрелка; переживает его смерть.
    /// Ядром пока НЕ читается: счёта и статистики у нас нет (`sim.statistics`).
    /// Поле держим потому, что без него нельзя будет начислить очки за
    /// убийство снарядом уже погибшего стрелка (`miscext2.script:443-464`), а
    /// добавить его задним числом = ещё один бамп `REPLAY_VERSION`.
    pub owner_player: u8,
    /// `objbase.weapon[ownerweaponind].damage` на момент выстрела — для
    /// `buseownerdamage`. Оригинал читает его В МОМЕНТ ВЗРЫВА; расхождение
    /// наблюдаемо, только если апгрейд урона завершится за время полёта
    /// (см. `docs/design/ya2-damage.md` §8).
    pub owner_damage: i32,
    /// `gObjProp[…].weapon[ownerweaponind].kind` — вид урона берётся у СЛОТА
    /// СТРЕЛКА, а не у типа снаряда (`doexplode.inc:80`).
    pub kind: u8,
    /// `TProj.trg`; в подавляющем большинстве случаев `None`.
    pub target: Option<Target>,
    /// Точка вылета (для клиента).
    pub start: V2,
    /// `TProj.dx,dy,dz` — точка прицеливания ПОСЛЕ разброса. Снаряд с
    /// бесконечным временем жизни взорвётся именно здесь; снаряд с конечным
    /// (картечь) — раньше, см. док структуры и [`Projectile::burst`].
    pub dest: V2,
    /// Абсолютные Y начала и конца полного пути, включая смещение дула.
    pub start_y: Fx,
    pub dest_y: Fx,
    /// Тиков до взрыва.
    pub fuse: u32,
}

impl Projectile {
    /// Точка, где снаряд взорвётся (и где обязан оборваться его полёт на
    /// клиенте). Для бесконечного времени жизни совпадает с `dest`.
    pub fn burst(&self, catalog: &[crate::weapon::WeaponType]) -> V2 {
        catalog
            .get(self.weapon as usize)
            .map_or(self.dest, |wt| wt.burst_point(self.start, self.dest))
    }

    /// Высота над нулевой отметкой карты. progress — доля пути до burst,
    /// в том числе при коротком взрывателе картечи.
    pub fn height_at(&self, catalog: &[crate::weapon::WeaponType], progress: Fx) -> Fx {
        self.arc(catalog, self.burst(catalog)).height(progress)
    }

    fn arc(&self, catalog: &[crate::weapon::WeaponType], burst: V2) -> crate::terrain_fire::Arc {
        let dist = (self.dest - self.start).len();
        let fraction = if burst == self.dest || dist == Fx::ZERO {
            Fx::ONE
        } else {
            ((burst - self.start).len() / dist).min(Fx::ONE)
        };
        let full = crate::terrain_fire::Arc {
            start: self.start_y,
            end: self.dest_y,
            apex: catalog
                .get(self.weapon as usize)
                .map_or(Fx::ZERO, |wt| wt.apex(dist)),
        };
        crate::terrain_fire::Arc {
            start: full.start,
            end: full.height(fraction),
            apex: full.apex * fraction * fraction,
        }
    }

    /// Доля пути 0..1 для интерполяции на клиенте: `1 - fuse/total`.
    /// `total = 0` — снаряд взрывается в этот же тик.
    pub fn progress(&self, total: u32) -> Fx {
        if total == 0 {
            return Fx::ONE;
        }
        Fx::ONE - Fx::from_num(self.fuse.min(total) as i32) / Fx::from_num(total as i32)
    }
}

/// Создать снаряд в мире (free-list, как у юнитов и зданий).
pub(crate) fn insert(w: &mut World, p: Projectile) {
    match w.free_projectiles.pop() {
        Some(i) => {
            let generation = w.projectiles[i as usize].generation + 1;
            w.projectiles[i as usize] = Projectile { generation, ..p };
        }
        None => w.projectiles.push(p),
    }
}

fn remove(w: &mut World, index: usize) {
    w.projectiles[index].alive = false;
    w.free_projectiles.push(index as u32);
}

/// Разброс точки прицеливания (`_weapon_CalcShotDispertion`,
/// `weapon.script:627-646`):
///
/// ```text
/// maxdisp = dist * disp * gc_pixels_to_tile / 2000
/// dx = tx + (1 - RandomExt*2) * maxdisp
/// dz = tz + (1 - RandomExt*2) * maxdisp
/// ```
///
/// `disp` хранится в тайлах, а формула домножает его на `gc_pixels_to_tile`,
/// поэтому эффективно `maxdisp = dist_тайлы · disp_px / 2000`. Разброс —
/// КВАДРАТ (оси независимы), и он растёт ЛИНЕЙНО с дистанцией.
///
/// `RandomExt` заменён на [`crate::rng::Rng`] мира: два броска, X затем Z, в
/// том же порядке, что в оригинале.
pub(crate) fn apply_dispersion(w: &mut World, from: V2, aim: V2, disp: Fx) -> V2 {
    if disp <= Fx::ZERO {
        return aim;
    }
    let dist = (aim - from).len();
    // disp хранится в тайлах, а формула домножает его на gc_pixels_to_tile
    // (160/3) — значит эффективно участвует ИСХОДНОЕ значение в пикселях.
    let maxdisp = dist * disp * 160 / 3 / 2000;
    let x = aim.x + signed_unit(w) * maxdisp;
    let y = aim.y + signed_unit(w) * maxdisp;
    V2::new(x, y)
}

/// `1 - RandomExt*2` — равномерно на `(-1, +1]`.
fn signed_unit(w: &mut World) -> Fx {
    Fx::ONE - random_unit(w) * 2
}

/// `RandomExt` — равномерно в [0, 1). Разрешение 2^-32 (полная дробная часть
/// Q32.32): мельче Fx всё равно не хранит.
pub(crate) fn random_unit(w: &mut World) -> Fx {
    Fx::from_bits((w.rng.next_u64() >> 32) as i64)
}

/// Выстрел: породить снаряд (или сразу разрешить «держателя»).
///
/// `slot_damage` — `objbase.weapon[i].damage` стрелка, `kind` — вид урона его
/// слота. Тип снаряда с `propagation = immediate` сюда не попадает: он
/// обрабатывается мгновенным уроном в `combat::attack` /
/// `building_combat::run` (`onaclanimationreachedattack.inc:36-60`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn fire(
    w: &mut World,
    weapon: u16,
    owner: Target,
    owner_player: u8,
    slot_damage: i32,
    kind: u8,
    dispersion: Fx,
    from: V2,
    aim: (V2, Option<Fx>),
    trg: Option<Target>,
) {
    let (aim, dest_y) = aim;
    let dest = apply_dispersion(w, from, aim, dispersion);
    launch(
        w,
        weapon,
        owner,
        owner_player,
        slot_damage,
        kind,
        Origin {
            dest_y,
            ..from.into()
        },
        dest,
        trg,
        0,
    );
}

/// unit.script:11520–11555, ontagstates.inc:398,434. Цель снарядов
/// отсутствует, разброс общий и считается от центра здания до выбора бойниц.
pub(crate) fn fire_tower(
    w: &mut World,
    wp: &crate::class::WeaponClass,
    mut volley: Volley,
    aim: V2,
) {
    let owner = Target::Building(volley.building);
    let b = &w.buildings[volley.building.index as usize];
    let player = b.owner;
    let damage = crate::upgrade::damage_of(w, player, true, b.class, wp.kind, wp.damage);
    let dest = apply_dispersion(w, volley.base, aim, wp.dispersion);
    volley.adjust(dest);
    launch(
        w,
        wp.weapon_type,
        owner,
        player,
        damage,
        wp.kind,
        Origin {
            pos: volley.base,
            height: volley.base_y,
            dest_y: None,
            volley: Some(volley),
        },
        dest,
        None,
        0,
    );
}

/// База для дочернего узла — положение родителя в момент разрыва.
/// Для залпа башни сохраняем XYZ и исходную Y цели, в остальных ветках
/// высоты определяются обычными правилами оружия.
#[derive(Clone, Copy)]
struct Origin {
    pos: V2,
    height: Fx,
    dest_y: Option<Fx>,
    volley: Option<Volley>,
}

impl From<V2> for Origin {
    fn from(pos: V2) -> Self {
        Self {
            pos,
            height: Fx::ZERO,
            dest_y: None,
            volley: None,
        }
    }
}

/// Максимальная глубина цепочки `sync`: в шиппящейся таблице она равна двум
/// (`PPOINTTTOW → PUSSTRELA2 → PUSSTRELA4..6`), но защита от цикла обязана
/// быть — каталог редактируется руками.
const MAX_SYNC_DEPTH: u32 = 4;

/// Высоты ShotPoints в тайлах (game/var/objcustom.cfg:26139,26150,26161).
/// weapon.script:508–520,525–535,1119–1129. Точку используют летящие
/// потомки залпа, в том числе три первых снаряда картечи пушки.
fn artillery_height(w: &World, owner: Target, weapon: u16) -> Option<Fx> {
    let unit = w.unit(owner.unit()?)?;
    match (w.class_of(unit).sid.as_str(), weapon) {
        (
            "cannon",
            weapon::W_NUCL2P
            | weapon::W_PUSSTRELAPUS
            | weapon::W_PUSSTRELA1PUS
            | weapon::W_PUSSTRELA2PUS,
        ) => Some(Fx::lit("0.5625")),
        ("howitzer", weapon::W_NUCL3M) => Some(Fx::lit("0.7125")),
        ("mortar", weapon::W_NUCL3MONONEW | weapon::W_NUCL3MONO) => Some(Fx::lit("0.4375")),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn launch(
    w: &mut World,
    weapon: u16,
    owner: Target,
    owner_player: u8,
    slot_damage: i32,
    kind: u8,
    mut origin: Origin,
    dest: V2,
    trg: Option<Target>,
    depth: u32,
) {
    // weapon.script:509,511,515–516,526, doexplode.inc:215–226.
    // NUCL2PTOW наследует XYZ корня. У четырёх помеченных узлов выбор
    // независимый, в порядке sync. У SHOTTOWER нет живого снаряда.
    if let Some(volley) = origin.volley {
        if matches!(
            weapon,
            weapon::W_PPOINTTTOW | weapon::W_PUSSTRELA | weapon::W_PUSSTRELA1 | weapon::W_SHOTTOWER
        ) {
            let shot = volley.select(w, weapon, dest);
            origin.pos = shot.start;
            origin.height = shot.height;
            if weapon == weapon::W_SHOTTOWER {
                w.tower_shots.push(shot);
            }
        }
    }
    let from = origin.pos;
    let Some(wt) = w.weapons.get(weapon as usize) else {
        return;
    };
    // «Держатель» (slightup + PlayOnce) не летит: он взрывается там же, где
    // создан, и в тот же миг порождает свой sync-список
    // (`weapon.script:900`, `915-916`; `doexplode.inc:215-226`).
    if wt.is_holder() {
        let sync = wt.sync.clone();
        explode_at(
            w,
            None,
            weapon,
            Some(owner),
            owner_player,
            slot_damage,
            kind,
            from,
            trg,
            depth,
        );
        if depth < MAX_SYNC_DEPTH {
            for child in sync {
                launch(
                    w,
                    child,
                    owner,
                    owner_player,
                    slot_damage,
                    kind,
                    origin,
                    dest,
                    trg,
                    depth + 1,
                );
            }
        }
        return;
    }
    // Осколок, разлетающийся «в случайную сторону» (`_weapon_ThrowRandom`,
    // weapon.script:957-964), рвётся ТАМ ЖЕ, где родился. Это осознанное
    // упрощение: скорость таких осколков 0.6..5.4 тайла/с (`physvalue*0.6`)
    // при гравитации 11.5, то есть до земли им доля тайла, а формулы броска в
    // скриптах нет вовсе — её задаёт нативный `TXThrowBehaviour`
    // (`projectiles.md` §9.1). Разбор — `docs/design/ya3-artillery.md` §3.
    if matches!(wt.propagation, Propagation::Random | Propagation::Random1) {
        explode_at(
            w,
            None,
            weapon,
            Some(owner),
            owner_player,
            slot_damage,
            kind,
            from,
            trg,
            depth,
        );
        return;
    }
    // `slightup` с КОНЕЧНЫМ временем жизни («раскрытие» бомбы гаубицы
    // `NUCLM`, weapon.script:333) не летит, но и не рвётся сразу: он ждёт
    // свои кадры на месте.
    let flying = matches!(wt.propagation, Propagation::Fly | Propagation::Angle);
    if !flying && !matches!(wt.life, crate::weapon::Life::Ticks(_)) {
        // Всё остальное (stand/randomsimulate) в этот срез не перенесено —
        // см. `docs/design/ya2-damage.md` §7 и `ya3-artillery.md` §3.
        return;
    }
    let dest = if flying { dest } else { from };
    let fuse = wt.flight_ticks((dest - from).len());
    let mut start_y = w.map.surface_height_at(from);
    let mut dest_y = w.map.surface_height_at(dest);
    // M4-ridge-fire §4.2, client/src/logic/projectiles.rs:23–30,503–527.
    // Стрелы и короткая картечь летят от дула к точке над поверхностью.
    let short_flight = wt.propagation == Propagation::Fly
        && (matches!(weapon, crate::weapon::W_STRELA | crate::weapon::W_OSTRELA)
            || matches!(wt.life, crate::weapon::Life::Ticks(_)));
    if let Some(volley) = origin.volley {
        start_y = origin.height;
        dest_y = volley.dest_y;
    } else if let Some(height) = origin.dest_y {
        // weapon.script:625–646,664–669. Разброс меняет только XZ.
        // Морской залп сохраняет исходную высоту и для дочернего ядра.
        if start_y < Fx::ZERO {
            start_y = Fx::lit("0.05");
        }
        dest_y = height;
    } else if let Some(height) = artillery_height(w, owner, weapon) {
        start_y += height;
    } else if short_flight {
        start_y += match owner {
            Target::Unit(_) => Fx::lit("0.8"),
            Target::Building(_) => Fx::from_num(2),
        };
    }
    if short_flight {
        dest_y += Fx::lit("0.15");
    }
    insert(
        w,
        Projectile {
            generation: 0,
            alive: true,
            weapon,
            owner: Some(owner),
            owner_player,
            owner_damage: slot_damage,
            kind,
            target: trg,
            start: from,
            dest,
            start_y,
            dest_y,
            fuse,
        },
    );
}

/// Отрезок, который снаряд пролетает за этот тик: позиции при взрывателе
/// `fuse` и `fuse − 1` на прямой `start → burst` (та же доля пути, что у
/// [`Projectile::progress`]; `total` — тики полёта, из которых заведён
/// взрыватель). Снаряд с нулевым временем полёта «шагает» сразу из точки
/// вылета в точку взрыва.
fn tick_segment(p: &Projectile, total: u32, burst: V2) -> (V2, V2) {
    if total == 0 {
        return (p.start, burst);
    }
    let d = burst - p.start;
    let pos = |fuse: u32| {
        let f = Fx::from_num(fuse.min(total) as i32) / Fx::from_num(total as i32);
        p.start + d.scale(Fx::ONE - f)
    };
    (pos(p.fuse), pos(p.fuse.saturating_sub(1)))
}

/// Фаза снарядов: тик взрывателей, столкновения («пробой», [`crate::impact`]),
/// взрывы, смерти.
pub(crate) fn run(w: &mut World) {
    // Один проход по возрастанию индекса — как у юнитов. Снаряд, воткнувшийся
    // в тело на шаге этого тика, взрывается в этом же тике в точке
    // пересечения (`nothing.inc:112-115`): `snap` перебивает `burst`.
    let mut exploded: Vec<(u32, Option<V2>)> = Vec::new();
    for i in 0..w.projectiles.len() {
        if !w.projectiles[i].alive {
            continue;
        }
        let p = &w.projectiles[i];
        let flying = p.fuse > 0;
        if let Some(wt) = w.weapons.get(p.weapon as usize) {
            let burst = p.burst(&w.weapons);
            let total = wt.flight_ticks((burst - p.start).len());
            // Столкновение — на шаге этого тика; у снаряда с нулевым временем
            // полёта шаг один, в момент взрыва.
            if flying || total == 0 {
                let (a, b) = tick_segment(p, total, burst);
                let arc = p.arc(&w.weapons, burst);
                let end = if total == 0 || p.fuse <= 1 {
                    Fx::ONE
                } else {
                    Fx::ONE - Fx::from_num(p.fuse - 1) / Fx::from_num(total)
                };
                let start = if total == 0 {
                    Fx::ZERO
                } else {
                    p.progress(total)
                };
                let span = end - start;
                let segment = crate::terrain_fire::Arc {
                    start: arc.height(start),
                    end: arc.height(end),
                    apex: arc.apex * span * span,
                };
                let st = crate::impact::step(w, p, a, b, segment.start, segment.end);
                let ground = crate::terrain_fire::contact(&w.map, a, b, segment, true);
                if let Some(t) = ground.filter(|&t| st.snap.is_none_or(|body| t < body)) {
                    w.projectiles[i].target = None;
                    exploded.push((i as u32, Some(a + (b - a).scale(t))));
                    continue;
                }
                w.projectiles[i].target = st.trg;
                if let Some(t) = st.snap {
                    exploded.push((i as u32, Some(a + (b - a).scale(t))));
                    continue;
                }
            }
        }
        if flying {
            w.projectiles[i].fuse -= 1;
            continue;
        }
        exploded.push((i as u32, None));
    }
    for (i, snap) in exploded {
        let i = i as usize;
        let p = w.projectiles[i].clone();
        remove(w, i);
        // Стрелок мог погибнуть в полёте: `GetGameObjectHandleByUniqueId`
        // вернёт 0, и урон пойдёт по ветке «ничей» (miscext2.script:502-507).
        let owner = p.owner.filter(|t| w.target_alive(*t));
        // Взрыв — в СОБСТВЕННОЙ точке снаряда (`doexplode.inc` берёт px,py,pz),
        // а не в точке прицеливания: для картечи это разные места, а для
        // воткнувшегося ядра — точка пересечения (`nothing.inc:112`).
        let at = snap.unwrap_or_else(|| p.burst(&w.weapons));
        explode_at(
            w,
            Some((i as u32, p.generation)),
            p.weapon,
            owner,
            p.owner_player,
            p.owner_damage,
            p.kind,
            at,
            p.target,
            0,
        );
    }
    // Отложенные точки урона (`_misc_ProjSimulatePointsProgress`,
    // miscext2.script:607-638) — в оригинале это глобальный такт
    // (`progress/progress.inc/nothing.inc:112-113`), а не такт снаряда.
    // Здесь же, а не отдельной фазой, чтобы их смерти легли в ту же фазу
    // смертей, что и смерти от взрывов; точка этого тика раньше чем через
    // 6 тиков не бьёт, поэтому место внутри фазы ненаблюдаемо.
    progress_simulate_points(w);
    crate::combat::apply_deaths(w);
}

/// `DoExplode` (`misc/projectile.inc/doexplode.inc:1-231`) — урон по площади
/// и по цели, определение СРЕДЫ взрыва и две независимые пачки потомков:
/// `customexplosions[explmedia]` (`:135-169`) и `childs` (`:172-211`).
///
/// Порядок внутри функции перенесён построчно, потому что он наблюдаем:
/// сначала урон (`:78-89`), потом среда (`:91-111`), потом
/// `customexplosions`, потом `childs`; каждая пачка тратит броски
/// [`crate::rng::Rng`] в том же порядке, что оригинал.
///
/// Что НЕ перенесено (см. `docs/design/m4-explosions.md`):
///
/// * воронка-декаль (`:114-118`) — визуал, ядро декалей не знает;
/// * подъём точки взрыва на гладь (`:22-27`) — у снаряда нет высоты.
#[allow(clippy::too_many_arguments)]
fn explode_at(
    w: &mut World,
    source: Option<(u32, u32)>,
    weapon: u16,
    owner: Option<Target>,
    owner_player: u8,
    owner_damage: i32,
    kind: u8,
    at: V2,
    trg: Option<Target>,
    depth: u32,
) {
    let Some(wt) = w.weapons.get(weapon as usize) else {
        return;
    };
    // damage = buseownerdamage ? объбаза стрелка : урон типа снаряда
    // (doexplode.inc:59-62).
    let damage = if wt.use_owner_damage {
        owner_damage
    } else {
        wt.damage
    };
    let radius = wt.radius;
    // doexplode.inc:30 — один и тот же тег для сброса цели, среды и разрыва.
    let collision_tag = w.map.tag_in_radius(at, 1, crate::map::Layer::Units);
    // Сброс ложной цели (doexplode.inc:31-53), кирпич N-K97. Три условия
    // сразу (`:31`): у оружия нет `buseownerdamage`, у снаряда включена
    // коллизия (`GetGameObjectMyCollisionDetection`,
    // [`crate::weapon::WeaponType::collision_detection`]), цель — здание либо
    // водный юнит (`_unit_IsWaterUnit`: `objprop.media = water`,
    // unit.script:80-89, проверка `media = water` в `:86`). Тогда, если тег
    // карты в радиусе 1 (`:30`) — не `building`/`wall` (`:33`), цель
    // снимается при ПУСТОМ списке
    // столкнувшихся тел (`:50-51`). Баг оригинала переносится: `bexists`
    // рождается как «есть хоть одно тело» (`:35`), а цикл `:39-46` умеет
    // только подтвердить `True`, поэтому при непустом списке БЕЗ цели сброса
    // нет — ядро, лёгшее рядом с чужим пехотинцем, бьёт потерянное здание.
    let trg = if !wt.use_owner_damage
        && wt.collision_detection()
        && trg.is_some_and(|t| match t {
            Target::Building(_) => true,
            Target::Unit(id) => w
                .unit(id)
                .is_some_and(|u| w.classes[u.class as usize].is_water()),
        }) {
        use crate::map::{TAG_BUILDING, TAG_WALL};
        if !matches!(collision_tag, TAG_BUILDING | TAG_WALL) && !crate::impact::any_body_at(w, at) {
            None
        } else {
            trg
        }
    } else {
        trg
    };
    // bAllowTrgDamage: «взрыв-держатель» зданию урона не наносит вовсе
    // (doexplode.inc:73-74).
    let targetable = wt.targetable();
    // `bskipdead := TObj(pobj).bdead` (doexplode.inc:72) — снимок ДО урона:
    // цель, умершая от этого же взрыва, потомков не отменяет.
    let mut skip_dead = trg.is_some_and(|t| !w.target_alive(t));

    // `explmedia := gc_obj_explmedia_default` (`:56`) — площадной удар
    // (`_misc_DoRoundDamage`) назначается ПЕРВЫМ источником среды, до цели,
    // воды и тега карты (`:83`, `:92-110`, кирпич N-K95).
    let mut round_media = crate::class::EXPLMEDIA_DEFAULT;
    if damage > 0 {
        if radius > Fx::ZERO {
            round_media = do_round_damage(w, at, radius, damage, owner, trg, kind);
        }
        // Прямой урон по цели: `bAllowTrgDamage and (trg<>0) and (owner<>trg)`
        // и цель жива (doexplode.inc:84-88).
        if let Some(trg) = trg {
            let allowed = targetable || !matches!(trg, Target::Building(_));
            if allowed && Some(trg) != owner && w.target_alive(trg) {
                crate::combat::do_damage(w, owner, trg, damage, kind);
            }
        }
    }

    let media = if round_media != crate::class::EXPLMEDIA_DEFAULT {
        round_media
    } else {
        explosion_media(w, at, trg, &mut skip_dead, Some(collision_tag))
    };
    if media == crate::class::EXPLMEDIA_DEFAULT || media >= crate::class::EXPLMEDIA_COUNT {
        // `explmedia` вне диапазона — обе пачки потомков пропущены целиком
        // (doexplode.inc:112). `syncweaponslist` (`:215-226`) при этом
        // выполняется всегда, но у нас он живёт в [`launch`].
        return;
    }

    w.projectile_impacts.push(ProjectileImpact {
        source,
        weapon,
        at,
        media,
        collision_tag,
    });

    // ---- customexplosions[explmedia] (doexplode.inc:135-169) ----------
    let custom = w
        .weapons
        .get(weapon as usize)
        .and_then(|wt| wt.custom_for(media))
        .cloned();
    if let Some(ce) = custom.filter(|c| !c.list.is_empty()) {
        for _ in 0..secondary_count(w, ce.min, ce.max) {
            let child = pick(w, &ce.list);
            // `not bskipdead and (trgHnd<>0) and CheckWeaponTargetable(child)`
            // → взрыв потомка ЗДЕСЬ ЖЕ, отдельным автоматом (:148-151).
            if hits_target_directly(w, child, trg, skip_dead) {
                explode_custom(
                    w,
                    child,
                    owner,
                    owner_player,
                    owner_damage,
                    kind,
                    at,
                    trg,
                    depth + 1,
                );
                continue;
            }
            // Закомментированного в оригинале фильтра «bskipdead + random1»
            // (:155-156) здесь нет намеренно: обломки сыплются и с мёртвого
            // здания («commented to let wooden debris appear on dead
            // building»).
            spawn_secondary(
                w,
                child,
                owner,
                owner_player,
                owner_damage,
                kind,
                at,
                trg,
                depth,
            );
        }
    }

    // ---- childs (doexplode.inc:172-211) --------------------------------
    spawn_childs(
        w,
        weapon,
        owner,
        owner_player,
        owner_damage,
        kind,
        at,
        trg,
        depth,
        skip_dead,
    );
}

/// `DoExplodeCustom` (`misc/projectile.inc/doexplodecustom.inc:1-205`) —
/// ОТДЕЛЬНЫЙ автомат, а не копия `DoExplode` (спека
/// `docs/spec/explosions-and-env.md` §3.3, десять отличий).
///
/// Вызывается на том же объекте-снаряде и в той же точке, вид оружия
/// передаётся глобальным регистром `IntRegister0` (`:4`) — у нас это
/// параметр `weapon`. Главное отличие — пункт 6 спеки: **рекурсия обрывается
/// на глубине 1**. Потомок при живой цели не запускает ещё один
/// `DoExplodeCustom`, а бьёт цель прямым уроном с
/// `weaponkind = gc_obj_weapon_kind_none` (`:126`, `:163`), то есть БЕЗ
/// вычета брони по видам урона: `protection[0]` у всех объектов нулевая —
/// `SetObjBaseProtection` заполняет только виды 1..5 и 7
/// (`unit.script:510-518`), нулевого не касается никто.
///
/// Прочие отличия, перенесённые здесь: нет сброса ложной цели (п. 3), нет
/// воронки (п. 9), `childs` ветвятся по `_weapon_CheckWeaponTargetable`, а не
/// по `propagation` (п. 7), и фильтра «мёртвое здание не сыплет `random1`»
/// нет (п. 8).
#[allow(clippy::too_many_arguments)]
fn explode_custom(
    w: &mut World,
    weapon: u16,
    owner: Option<Target>,
    owner_player: u8,
    owner_damage: i32,
    kind: u8,
    at: V2,
    trg: Option<Target>,
    depth: u32,
) {
    let Some(wt) = w.weapons.get(weapon as usize) else {
        return;
    };
    // `:33-39`: `ownerdamage := damage` ТОЛЬКО в ветке `buseownerdamage`;
    // иначе переменная остаётся нулём (в шиппящемся каталоге ветка
    // недостижима — ни один элемент `childs`/`customexplosions` не помечен
    // `buseownerdamage`, `weapon.script:443-445`).
    let (damage, own_damage) = if wt.use_owner_damage {
        (owner_damage, owner_damage)
    } else {
        (wt.damage, 0)
    };
    let radius = wt.radius;
    let targetable = wt.targetable();
    let mut skip_dead = trg.is_some_and(|t| !w.target_alive(t));

    // Тот же порядок источников `explmedia`, что в `DoExplode` (`:56`, `:83`),
    // кирпич N-K95.
    let mut round_media = crate::class::EXPLMEDIA_DEFAULT;
    if damage > 0 {
        if radius > Fx::ZERO {
            round_media = do_round_damage(w, at, radius, damage, owner, trg, kind);
        }
        if let Some(trg) = trg {
            let allowed = targetable || !matches!(trg, Target::Building(_));
            if allowed && Some(trg) != owner && w.target_alive(trg) {
                crate::combat::do_damage(w, owner, trg, damage, kind);
            }
        }
    }

    let media = if round_media != crate::class::EXPLMEDIA_DEFAULT {
        round_media
    } else {
        explosion_media(w, at, trg, &mut skip_dead, None)
    };
    if media == crate::class::EXPLMEDIA_DEFAULT || media >= crate::class::EXPLMEDIA_COUNT {
        return;
    }

    // ---- customexplosions (doexplodecustom.inc:107-141) ----------------
    let custom = w
        .weapons
        .get(weapon as usize)
        .and_then(|wt| wt.custom_for(media))
        .cloned();
    if let Some(ce) = custom.filter(|c| !c.list.is_empty()) {
        for _ in 0..secondary_count(w, ce.min, ce.max) {
            let child = pick(w, &ce.list);
            if hits_target_directly(w, child, trg, skip_dead) {
                deliver_child_damage(w, child, owner, own_damage, trg);
                continue;
            }
            spawn_secondary(
                w,
                child,
                owner,
                owner_player,
                owner_damage,
                kind,
                at,
                trg,
                depth,
            );
        }
    }

    // ---- childs (doexplodecustom.inc:144-183) --------------------------
    let (min, max, list) = match w.weapons.get(weapon as usize) {
        Some(wt) => (wt.child_min, wt.child_max, wt.childs.clone()),
        None => return,
    };
    if list.is_empty() {
        return;
    }
    for _ in 0..secondary_count(w, min, max) {
        let child = pick(w, &list);
        // Отличие 7: здесь ветвление по `CheckWeaponTargetable`, а не по
        // `propagation` (`:157` против `doexplode.inc:185`).
        if hits_target_directly(w, child, trg, skip_dead) {
            deliver_child_damage(w, child, owner, own_damage, trg);
            continue;
        }
        if w.weapons.get(child as usize).map(|c| c.propagation) == Some(Propagation::RandomSimulate)
        {
            simulate_point(w, child, owner, at);
            continue;
        }
        spawn_secondary(
            w,
            child,
            owner,
            owner_player,
            owner_damage,
            kind,
            at,
            trg,
            depth,
        );
    }
}

/// `not bskipdead and (trgHnd<>0) and _weapon_CheckWeaponTargetable(child)`
/// (`doexplode.inc:148`, `doexplodecustom.inc:120`, `:157`) — потомок
/// действует ПО ЦЕЛИ, а не рождается объектом.
fn hits_target_directly(w: &World, child: u16, trg: Option<Target>, skip_dead: bool) -> bool {
    !skip_dead
        && trg.is_some()
        && w.weapons
            .get(child as usize)
            .is_some_and(|c| c.targetable())
}

/// Прямой удар потомка внутри `DoExplodeCustom` (`:122-126`, `:159-163`):
/// урон — свой либо унаследованный `ownerdamage`, вид урона — ВСЕГДА
/// `gc_obj_weapon_kind_none` (`dmscript.global:279`), то есть броня по видам
/// урона не вычитается.
fn deliver_child_damage(
    w: &mut World,
    child: u16,
    owner: Option<Target>,
    own_damage: i32,
    trg: Option<Target>,
) {
    let Some(trg) = trg else {
        return;
    };
    let Some(cw) = w.weapons.get(child as usize) else {
        return;
    };
    let damage = if cw.use_owner_damage {
        own_damage
    } else {
        cw.damage
    };
    crate::combat::do_damage(w, owner, trg, damage, crate::class::KIND_NONE);
}

/// Среда взрыва (`doexplode.inc:91-111`, `doexplodecustom.inc:69-89`).
///
/// Порядок источников: `objprop.explmedia` ЦЕЛИ → вода → тег карты в радиусе
/// одной полуклетки. Вклад площадного урона (`_misc_DoRoundDamage` возвращает
/// среду задетых объектов, `miscext2.script:591-592`) — кирпич N-K95, у нас
/// его пока нет.
///
/// Побочный эффект перенесён вместе с веткой: тег `building`/`wall` взводит
/// `bskipdead` (`:101-104`), гася удар потомков по цели и каменные обломки.
fn explosion_media(
    w: &World,
    at: V2,
    trg: Option<Target>,
    skip_dead: &mut bool,
    collision_tag: Option<u8>,
) -> u8 {
    use crate::class::{EXPLMEDIA_BUILDING, EXPLMEDIA_DEFAULT, EXPLMEDIA_GRASS, EXPLMEDIA_WATER};
    use crate::map::{
        Layer, TAG_BRIDGE, TAG_BUILDING, TAG_LANDBORDER, TAG_NONE, TAG_STRETCHLAND, TAG_TERRAIN,
        TAG_WALL, TAG_WATER, TAG_WATERBORDER,
    };

    // `:92-93` — среда ЦЕЛИ. У зданий она общая (`unit.script:464`), у
    // юнитов лежит в классе.
    let mut media = match trg {
        Some(Target::Building(_)) => EXPLMEDIA_BUILDING,
        Some(Target::Unit(id)) => w
            .unit(id)
            .map_or(EXPLMEDIA_DEFAULT, |u| w.classes[u.class as usize].explmedia),
        None => EXPLMEDIA_DEFAULT,
    };
    if media != EXPLMEDIA_DEFAULT {
        return media;
    }
    // `:94-95` — вода.
    if w.map.is_water_at(at) {
        return EXPLMEDIA_WATER;
    }
    // `:99-110` — тег карты: `GetMapCollisionTagInRadius(px, pz, 1, True)`
    // (`:30`), максимум по 3×3 полуклеткам.
    let tag = collision_tag.unwrap_or_else(|| w.map.tag_in_radius(at, 1, Layer::Units));
    match tag {
        TAG_BUILDING | TAG_WALL => {
            *skip_dead = true;
            media = EXPLMEDIA_BUILDING;
        }
        TAG_WATER => media = EXPLMEDIA_WATER,
        TAG_STRETCHLAND | TAG_BRIDGE | TAG_TERRAIN | TAG_LANDBORDER | TAG_WATERBORDER => {
            media = EXPLMEDIA_GRASS;
        }
        _ => {}
    }
    if media == EXPLMEDIA_DEFAULT && tag == TAG_NONE {
        media = EXPLMEDIA_GRASS;
    }
    media
}

/// `count := mincount + floor(RandomExt*(1 + maxcount - mincount))`
/// (`doexplode.inc:139`, `:176`) — один бросок на пачку.
fn secondary_count(w: &mut World, min: u16, max: u16) -> u64 {
    let span = u64::from(1 + max.saturating_sub(min));
    u64::from(min) + w.rng.range(span.max(1))
}

/// `list.Get(floor(RandomExt*count))` (`doexplode.inc:143-144`, `:180-181`) —
/// один бросок на потомка.
fn pick(w: &mut World, list: &[u16]) -> u16 {
    list[w.rng.range(list.len() as u64) as usize % list.len()]
}

/// Рождение вторичного снаряда (`_weapon_CreateProjectileByWeaponID`,
/// `doexplode.inc:165`, `:206`).
///
/// Цель передаётся НЕ всегда: `tmpHnd` заводится заново на каждого потомка и
/// получает `trgHnd`, только если потомок НЕ `random1` (`:159-160`,
/// `:200-201`). То есть разлетающийся обломок (`debrisstone`, `debriswood`,
/// `POINTOTVZRIVFRAME`) бьёт исключительно по площади.
#[allow(clippy::too_many_arguments)]
fn spawn_secondary(
    w: &mut World,
    child: u16,
    owner: Option<Target>,
    owner_player: u8,
    owner_damage: i32,
    kind: u8,
    at: V2,
    trg: Option<Target>,
    depth: u32,
) {
    if depth + 1 >= MAX_SYNC_DEPTH {
        return;
    }
    let propagation = w.weapons.get(child as usize).map(|c| c.propagation);
    let trg = trg.filter(|_| propagation != Some(Propagation::Random1));
    let Some(o) = owner else {
        // Стрелок погиб — осколок ничей: у оригинала это `ownerHnd = 0`,
        // урон идёт по ветке «ничей» (miscext2.script:502-507). Нашему
        // `launch` нужен Target, поэтому взрываем осколок напрямую.
        explode_at(
            w,
            None,
            child,
            None,
            owner_player,
            owner_damage,
            kind,
            at,
            trg,
            depth + 1,
        );
        return;
    };
    launch(
        w,
        child,
        o,
        owner_player,
        owner_damage,
        kind,
        at.into(),
        at,
        trg,
        depth + 1,
    );
}

/// `gc_MaxProjSimulatePoints = 2048` (`dmscript.global:124`) — длина кольца
/// отложенных точек урона.
pub const MAX_SIMULATE_POINTS: u16 = 2048;

/// Слот кольца отложенных точек урона (`TProjSimulatePoint`,
/// classes.script:4369-4375).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimulatePoint {
    /// `weaponid` — тип, чьи `radius` и `damage` пойдут в удар (`:622`).
    pub weapon: u16,
    /// `owner` — у оригинала `uniqueid` стрелка, разрешаемый хендлом В МОМЕНТ
    /// удара (`GetGameObjectHandleByUniqueId`, `:622`): погибший стрелок даёт
    /// «ничей» урон. У нас то же: [`Target`] с поколением, живость
    /// проверяется при ударе.
    pub owner: Option<Target>,
    /// `px, pz` — точка удара (уже со смещением).
    pub at: V2,
    /// Тик, с которого точка бьёт (`damagetime`, у оригинала — игровые
    /// секунды; удар при `gametime >= damagetime`, `:620`).
    pub fire_tick: u64,
}

/// Кольцо отложенных точек урона `randomsimulate` — `gProjSimulatePoints`
/// (`TProjSimulatePoints`, classes.script:4377-4381).
///
/// Хранится РАЗРЕЖЕННО: занятые слоты в `BTreeMap<индекс, точка>`, а не
/// массив на 2048 записей — снапшот и state-hash не таскают 2048 пустых
/// слотов, а обход по возрастанию ключа в точности повторяет
/// `for i:=0 to gc_MaxProjSimulatePoints-1` оригинала (`:616`). Поле
/// `maxdamagetime` (гейт «есть ли что бить», `nothing.inc:112`) не нужно:
/// его роль играет непустота карты.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimulatePoints {
    /// `curind` — индекс, который получит следующая точка (`:726`).
    pub cur: u16,
    /// Занятые слоты по возрастанию индекса.
    pub slots: BTreeMap<u16, SimulatePoint>,
}

/// Отложенная точка урона — `_misc_ProjSimulatePoint` (miscext2.script:
/// 641-728; вызовы `doexplode.inc:193`, `doexplodecustom.inc:168`). Кирпич
/// N-K96, разбор — `docs/design/m4-simulate-points.md`.
///
/// Оригинал не создаёт объекта: точка кладётся в кольцо на 2048 слотов
/// (`ind := newind mod (2048-1)` при переполнении, `:697-698`), **занятый
/// слот бьёт немедленно** (`:700-701`), смещение — `dst = rnd·1.3` тайла
/// (`:706`, `:711`) по случайному направлению `VectorRotateY(dst, 0, 0,
/// RandomExt·360)` (`:716-718`), задержка `damagetime` — `:703-714` (см.
/// [`scatter_delay`]). Удар — прямой `_misc_DoRoundDamage(px, pz, radius,
/// damage, owner, trg=0, weaponkind=0, bsimulation=True)` (`:622`), без
/// `DoExplode` типа-точки: ни потомков, ни `sync`, ни среды.
///
/// Броски [`crate::rng::Rng`] на точку: 12 на гауссово смещение
/// ([`standard_normal`]), один на `damagetime` (`:714`), один на угол
/// (`:718`). У оригинала — четыре `RandomExt` (`:644` — сид, который
/// дальше не используется; `:685`, `:714`, `:718`) плюс свой LCG на сиде
/// `:685`; поток ГПСЧ у нас другой по определению, поэтому счёт бросков
/// не выравнивается.
fn simulate_point(w: &mut World, child: u16, owner: Option<Target>, at: V2) {
    // `:697-698` — кольцо: `ind mod (gc_MaxProjSimulatePoints-1)`, то есть по
    // модулю 2047, а не 2048 (после первого круга слот 0 не используется).
    let mut ind = w.simulate_points.cur;
    if ind > MAX_SIMULATE_POINTS - 1 {
        ind %= MAX_SIMULATE_POINTS - 1;
    }
    // `:700-701` — занятый слот бьёт сейчас, не дожидаясь `damagetime`.
    if let Some(old) = w.simulate_points.slots.remove(&ind) {
        fire_simulate_point(w, &old);
    }
    // `:707-711`
    let rnd = scatter_roll(w);
    // `const maxdst = 1.3` (`:706`), `dst := rnd*maxdst` (`:711`).
    let dst = rnd * Fx::from_num(13) / 10;
    // `:712-714`
    let delay = scatter_delay(w, rnd);
    // `:716-718` — `dx := dst; VectorRotateY(dx, dy, dz, RandomExt*360)`.
    let offset = crate::rotate::rotate_y(dst, random_unit(w) * 360);
    // `damagetime := GetGameTime + damagetime` (`:723`), удар при
    // `gametime >= damagetime` (`:620`): первый тик, чей момент не раньше
    // срока, — `ceil(секунды · TICK_RATE)`.
    let fire_tick = w.tick
        + (delay * Fx::from_num(crate::TICK_RATE))
            .ceil()
            .to_num::<u64>();
    w.simulate_points.slots.insert(
        ind,
        SimulatePoint {
            weapon: child,
            owner,
            at: at + offset,
            fire_tick,
        },
    );
    // `:726`
    w.simulate_points.cur = ind + 1;
}

/// Удар отложенной точки — `_misc_DoRoundDamage(px, pz, gWeapons[id].radius,
/// gWeapons[id].damage, GetGameObjectHandleByUniqueId(owner), 0, 0, True)`
/// (`miscext2.script:622`, `:701`).
///
/// Ветка `bsimulation` у `_misc_DoRoundDamage` отличается от прочих ТОЛЬКО
/// окном выборки кандидатов: `r` с `bAddRadius = True` (`:568-569`) вместо
/// `r + cMaxExplMediaR` (`:574`) — см. заметку у [`do_round_damage`]: в
/// нашей модели окна оба варианта дают один и тот же набор попаданий, а
/// возвращаемая среда взрыва здесь выбрасывается, как у оригинала (`:622`
/// результат не читается).
fn fire_simulate_point(w: &mut World, p: &SimulatePoint) {
    let Some(wt) = w.weapons.get(p.weapon as usize) else {
        return;
    };
    let (radius, damage) = (wt.radius, wt.damage);
    // Погибший стрелок → хендл 0 → «ничей» урон (`GetGameObjectHandleByUniqueId`).
    let owner = p.owner.filter(|t| w.target_alive(*t));
    // `weaponkind = 0` = `gc_obj_weapon_kind_none` (dmscript.global:279).
    do_round_damage(
        w,
        p.at,
        radius,
        damage,
        owner,
        None,
        crate::class::KIND_NONE,
    );
}

/// `_misc_ProjSimulatePointsProgress` (`miscext2.script:607-638`): обход
/// кольца по возрастанию индекса, каждая точка со сроком `<=` текущего
/// момента бьёт и освобождает слот (`:620-629`).
pub(crate) fn progress_simulate_points(w: &mut World) {
    // `if gProjSimulatePoints.maxdamagetime > 0` (`nothing.inc:112`).
    if w.simulate_points.slots.is_empty() {
        return;
    }
    let tick = w.tick;
    let due: Vec<u16> = w
        .simulate_points
        .slots
        .iter()
        .filter(|(_, p)| tick >= p.fire_tick)
        .map(|(i, _)| *i)
        .collect();
    for i in due {
        if let Some(p) = w.simulate_points.slots.remove(&i) {
            fire_simulate_point(w, &p);
        }
    }
}

/// `rnd` осколка (`miscext2.script:707-711`):
///
/// ```text
/// rnd := 0.36 + RandomGaussExt(0.425, 0, -2, 2);     // :707
/// if rnd < 0 then rnd := 1 + rnd                     // :708  (перенос)
/// else if rnd > 1 then rnd := 1 - (rnd - 1);         // :710  (отражение)
/// ```
fn scatter_roll(w: &mut World) -> Fx {
    let mut rnd = Fx::from_num(36) / 100
        + random_gauss_ext(
            w,
            Fx::from_num(425) / 1000,
            Fx::ZERO,
            Fx::from_num(-2),
            Fx::from_num(2),
        );
    if rnd < Fx::ZERO {
        rnd += Fx::ONE;
    } else if rnd > Fx::ONE {
        rnd = Fx::ONE - (rnd - Fx::ONE);
    }
    rnd
}

/// Задержка удара в секундах (`miscext2.script:703-714`):
///
/// ```text
/// const mintime = 0.275; const maxtime = 0.64;                        // :703-704
/// newmaxtime := mintime + (maxtime-mintime)*0.5 + (maxtime-mintime)*rnd*0.5;  // :712
/// timedelta  := rnd*(newmaxtime-mintime);                             // :713
/// damagetime := mintime + timedelta + RandomExt*(newmaxtime-mintime-timedelta); // :714
/// ```
fn scatter_delay(w: &mut World, rnd: Fx) -> Fx {
    let mintime = Fx::from_num(275) / 1000;
    let maxtime = Fx::from_num(64) / 100;
    let span = maxtime - mintime;
    let newmaxtime = mintime + span / 2 + span * rnd / 2;
    let timedelta = rnd * (newmaxtime - mintime);
    mintime + timedelta + random_unit(w) * (newmaxtime - mintime - timedelta)
}

/// `RandomGaussExt(stndrdDev, offset, min, max)` (`miscext2.script:683-694`):
/// `Clamp(offset + stndrdDev*y/2, min, max)`, где `y ~ N(0, 1)`. Обратите
/// внимание на `/2` (`:693`): при параметре 0.425 фактическое σ результата —
/// 0.2125.
fn random_gauss_ext(w: &mut World, stddev: Fx, offset: Fx, min: Fx, max: Fx) -> Fx {
    let y = standard_normal(w);
    (offset + stddev * y / 2).clamp(min, max)
}

/// `y ~ N(0, 1)` без float и без `Ln`/`sqrt`: оригинал берёт полярный метод
/// Марсальи на собственном LCG (`miscext2.script:686-692`), у нас — **сумма
/// двенадцати равномерных минус 6** (распределение Ирвина–Холла, n = 12):
/// матожидание 0, дисперсия ровно 12·(1/12) = 1, носитель `[-6, 6]` —
/// дальше оригинал всё равно режет `Clamp`. Двенадцать бросков
/// [`random_unit`] на вызов, число бросков ПОСТОЯННО (у полярного метода
/// оно случайно).
fn standard_normal(w: &mut World) -> Fx {
    let mut s = Fx::ZERO;
    for _ in 0..12 {
        s += random_unit(w);
    }
    s - Fx::from_num(6)
}

/// Осколки взрыва — `childs` (`doexplode.inc:172-211`).
///
/// ```text
/// count := mincount + floor(random*(1+maxcount-mincount))   // :176
/// вид   := list[floor(random*childcount)]                   // :180-181
/// ```
///
/// Два броска ГПСЧ на осколок, как у оригинала (счёт и вид), и ровно в том же
/// порядке.
///
/// Ветвление `:185`: при ЖИВОЙ цели осколок, который не `random1` и не
/// `slightup`, не рождается объектом, а взрывается тут же отдельным автоматом
/// `DoExplodeCustom` (`:187-188`). Мёртвая цель (`bskipdead`) плюс `random1`
/// — осколок выбрасывается вовсе (`:196-197`, «to remove stone debris from
/// mortar fire to already dead building»).
#[allow(clippy::too_many_arguments)]
fn spawn_childs(
    w: &mut World,
    weapon: u16,
    owner: Option<Target>,
    owner_player: u8,
    owner_damage: i32,
    kind: u8,
    at: V2,
    trg: Option<Target>,
    depth: u32,
    skip_dead: bool,
) {
    let Some(wt) = w.weapons.get(weapon as usize) else {
        return;
    };
    let (min, max, list) = (wt.child_min, wt.child_max, wt.childs.clone());
    if list.is_empty() {
        return;
    }
    for _ in 0..secondary_count(w, min, max) {
        let child = pick(w, &list);
        let propagation = w.weapons.get(child as usize).map(|c| c.propagation);
        let scattered =
            propagation == Some(Propagation::Random1) || propagation == Some(Propagation::SlightUp);
        if !skip_dead && trg.is_some() && !scattered {
            explode_custom(
                w,
                child,
                owner,
                owner_player,
                owner_damage,
                kind,
                at,
                trg,
                depth + 1,
            );
            continue;
        }
        if propagation == Some(Propagation::RandomSimulate) {
            simulate_point(w, child, owner, at);
            continue;
        }
        // `:196-197` — мёртвое здание каменных обломков не сыплет.
        if skip_dead && propagation == Some(Propagation::Random1) {
            continue;
        }
        spawn_secondary(
            w,
            child,
            owner,
            owner_player,
            owner_damage,
            kind,
            at,
            trg,
            depth,
        );
    }
}

/// `cMaxExplMediaR = 225/gc_pixels_to_tile` (`miscext2.script:565`) —
/// `225 / (160/3) = 675/160 = 135/32 = 4.21875` тайла ровно (`gc_pixels_to_tile
/// = 53.3333333`, `dmscript.global:172`). Раздвигает радиус ВЫБОРКИ кандидатов
/// (не радиус попадания — тот определяется `explradius` внутри цикла) для всех
/// взрывов, кроме стрелы: `_misc_MakeListObjectsInRadius(x, y, r+cMaxExplMediaR,
/// ...)` (`:574`) против голого `r` у стрелы (`:572`).
fn max_expl_media_radius() -> Fx {
    Fx::from_num(135) / Fx::from_num(32)
}

/// `_misc_DoRoundDamage` (`miscext2.script:562-604`).
///
/// Буквальности, которые здесь важны и проверяются тестами:
///
/// * **здания выпадают из площади всегда** (`:589`, `not bbuilding`);
/// * потолок задетых `floor(1+(r/0.35)²)` (`:576`) — «толпа в одной точке»
///   получает не больше `count` попаданий;
/// * **дружественного огня не существует как исключения**: фильтра по
///   владельцу нет, свои получают урон наравне с чужими;
/// * стрелка (`weaponkind = arrow`) сравнивает дистанцию с чистым `r`, все
///   прочие — с `r + explradius(кандидата)`;
/// * сам стрелок (`owner`) из списка исключается ЦЕЛИКОМ (даже из вклада в
///   среду взрыва); цель `trg` — **только из получения повторного урона**
///   (`:593`, `if trg<>dmgHnd`), геометрию и среду она проходит наравне со
///   всеми (`:591-592`), кирпич N-K95;
/// * **радиус выборки кандидатов**: голый `r` для стрелы, `r + cMaxExplMediaR`
///   (4.21875 тайла) для остальных (`:569-574`) — см. [`max_expl_media_radius`].
///   Третья ветка оригинала, `bsimulation = True` (отложенные точки, `:568-569`):
///   `r` с `bAddRadius = True`, то есть окно `floor(r/4)+1` ячеек решётки по 4
///   тайла (misc.script:2649-2650) — не меньше 4 тайлов от точки, а круг
///   попадания у неё `r + explradius ≤ 0.28 + 1.97`. Оба окна — надмножества
///   круга попадания, поэтому у нас ветка симуляции идёт как «не стрела»
///   (кирпич N-K96, тест `deferred_point_uses_the_non_arrow_hit_rule`);
/// * возвращает СРЕДУ ВЗРЫВА (`explmedia`) любого задетого небуквенного
///   кандидата с ненулевым `explmedia` (`:591-592`) — вызывающая сторона
///   использует её как первый источник `explmedia`, до проверки самой цели,
///   воды и тега карты (`doexplode.inc:83`, `:92-110`).
///
/// Порядок обхода: у оригинала это `gScanGrid` сверху вниз, и из скриптов он
/// не выводится (`projectiles.md` §9.8), а «последний прошедший фильтр кандидат
/// задаёт `Result`» делает эту среду формально зависимой от порядка. У нас —
/// по ВОЗРАСТАНИЮ индекса юнита внутри тайла и тайлов по возрастанию `(ty, tx)`:
/// детерминизм важнее буквальности, потому что буквальности здесь нет; на
/// урон порядок не влияет (`victims` сортируется отдельно), а на `explmedia`
/// в поставке влияет только при нескольких РАЗНЫХ типах среды в одном взрыве
/// одновременно — на практике это редкая клетка (соседство корабль/суша).
///
/// Кандидаты берутся из пространственной решётки, а не проходом по всем
/// юнитам: при 20k армий и сотнях взрывов за тик полный проход стоил бы
/// миллионы сравнений (разбор — `ya2-damage.md` §9).
pub(crate) fn do_round_damage(
    w: &mut World,
    at: V2,
    radius: Fx,
    damage: i32,
    owner: Option<Target>,
    trg: Option<Target>,
    kind: u8,
) -> u8 {
    let cap = weapon::round_damage_cap(radius);
    if cap == 0 {
        return crate::class::EXPLMEDIA_DEFAULT;
    }
    let barrow = kind == KIND_ARROW;
    // Радиус выборки кандидатов (`miscext2.script:569-574`): голый `r` для
    // стрелы, `r + cMaxExplMediaR` для остальных. Не путать с радиусом
    // ПОПАДАНИЯ — тот учитывает `explradius` конкретного кандидата (`:589`).
    let reach = if barrow {
        radius.ceil().to_num::<i32>()
    } else {
        (radius + max_expl_media_radius()).ceil().to_num::<i32>()
    };
    let mut victims: Vec<UnitId> = Vec::new();
    let mut media = crate::class::EXPLMEDIA_DEFAULT;
    let grid = std::mem::take(&mut w.scratch.grid);
    let (cx, cy) = crate::map::Map::tile_of(at);
    for ty in cy - reach..=cy + reach {
        for tx in cx - reach..=cx + reach {
            for i in grid.iter_tile(&w.map, tx, ty) {
                let i = i as usize;
                if !w.units[i].is_playable() {
                    continue;
                }
                let id = UnitId {
                    index: i as u32,
                    generation: w.units[i].generation,
                };
                let me = Target::Unit(id);
                // Стрелок исключён целиком (`:583`, `owner<>dmgHnd`); цель —
                // ниже, только из повторного урона.
                if owner == Some(me) {
                    continue;
                }
                // Попадание: стрела — `dist < r`, прочие — `dist < r +
                // explradius(кандидата)` (miscext2.script:589). У пехоты и
                // конницы `explradius` не присваивается (ноль), у артиллерии
                // 25-50 px, у кораблей 25-105 px
                // ([`crate::UnitClass::explradius`], кирпич N-K81b); «стрела
                // бьёт кого угодно при listcount > 300» не переносится — это
                // свойство клеточного списка движка, а не правило
                // (`ya2-damage.md` §7).
                let expl = if barrow {
                    Fx::ZERO
                } else {
                    w.classes[w.units[i].class as usize].explradius
                };
                if (w.units[i].pos - at).len() >= radius + expl {
                    continue;
                }
                // `:591-592` — среда любого задетого небуквенного кандидата
                // (не только цели) задаёт `explmedia`; у стрелы этого нет.
                if !barrow {
                    let m = w.classes[w.units[i].class as usize].explmedia;
                    if m != crate::class::EXPLMEDIA_DEFAULT {
                        media = m;
                    }
                }
                // `:593` — цель проверку прошла (геометрию и среду выше уже
                // отдала), но повторный урон получает через прямой удар
                // `bAllowTrgDamage`, не отсюда.
                if trg == Some(me) {
                    continue;
                }
                victims.push(id);
            }
        }
    }
    w.scratch.grid = grid;
    // Потолок применяется ПОСЛЕ сортировки по индексу: иначе «кому не
    // достанется» зависело бы от порядка обхода решётки.
    victims.sort_unstable();
    victims.truncate(cap as usize);
    for v in victims {
        crate::combat::do_damage(w, owner, Target::Unit(v), damage, kind);
    }
    media
}

/// Взрыв «на месте», без летящего снаряда: ровно то, что делает
/// `_weapon_CreateProjectileByWeaponID` для `slightup + PlayOnce`
/// («держатель») и для `random1` — оба у нас рвутся там, где созданы
/// (см. [`launch`]). Точка входа для взрыва обломков при смерти здания
/// (`_unit_DoExplosion`, unit.script:11492).
pub(crate) fn detonate_at(
    w: &mut World,
    weapon: u16,
    owner: Option<Target>,
    owner_player: u8,
    kind: u8,
    at: V2,
) {
    // `trgHnd = 0` (unit.script:11492): цели у обломка нет, только площадь.
    explode_at(w, None, weapon, owner, owner_player, 0, kind, at, None, 0);
}

/// Живые снаряды (HUD, отладка, тесты).
pub fn alive(w: &World) -> usize {
    w.projectiles.iter().filter(|p| p.alive).count()
}

/// Снаряды, летящие в здание `id` (для клиента: подсветка обстрела).
pub fn incoming(w: &World, id: BuildingId) -> usize {
    w.projectiles
        .iter()
        .filter(|p| p.alive && p.target == Some(Target::Building(id)))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Map;
    use crate::scenario;

    /// `explradius` ЦЕЛИ раздвигает круг попадания (`_misc_DoRoundDamage`,
    /// miscext2.script:589, кирпич N-K81b): взрыв радиуса 0.65 в 1.2 тайла
    /// от корпуса с `explradius = 1.5` (фрегат, 80 px) задевает его, а от
    /// пехоты (`explradius = 0`) — нет; стрела (`barrow`) корпус не видит.
    #[test]
    fn explradius_of_the_target_widens_the_hit_circle() {
        let mut classes = scenario::m1_classes();
        let mut ship = classes[scenario::CLASS_PIKEMAN as usize].clone();
        ship.sid = "hull".into();
        ship.maxhp = 10_000;
        ship.explradius = Fx::from_num(3) / 2;
        classes.push(ship);
        let hull = classes.len() as u16 - 1;
        let mut w = World::new(1, Map::open(64, 64), classes);
        let at = V2::new(Fx::from_num(20), Fx::from_num(20));
        let off = V2::new(Fx::from_num(12) / 10, Fx::ZERO);
        let s = w.spawn(1, hull, at + off);
        let m = w.spawn(1, scenario::CLASS_PIKEMAN, at - off);
        w.step(&[]);
        let (hs, hm) = (w.unit(s).unwrap().hp, w.unit(m).unwrap().hp);
        let r = Fx::from_num(65) / 100;
        do_round_damage(
            &mut w,
            at,
            r,
            100,
            None,
            None,
            crate::class::KIND_CANNONBALL,
        );
        assert_eq!(w.unit(s).unwrap().hp, hs - 100, "1.2 < 0.65 + 1.5");
        assert_eq!(w.unit(m).unwrap().hp, hm, "1.2 > 0.65");
        do_round_damage(&mut w, at, r, 100, None, None, crate::class::KIND_ARROW);
        assert_eq!(
            w.unit(s).unwrap().hp,
            hs - 100,
            "стрела explradius не учитывает"
        );
    }

    /// Правило 1 (кирпич N-K95): `_misc_DoRoundDamage` возвращает `explmedia`
    /// задетого КАНДИДАТА, а не только цели (`miscext2.script:591-592`) — до
    /// этого кирпича функция ничего не возвращала вовсе. Цель (пикинёр,
    /// `explmedia = default`) взрыв не задел бы средой, но рядом стоит
    /// «корпус» (`explmedia = ship`) — он и задаёт результат.
    #[test]
    fn area_damage_reports_the_environment_of_a_hit_bystander() {
        let mut classes = scenario::m1_classes();
        let mut ship = classes[scenario::CLASS_PIKEMAN as usize].clone();
        ship.sid = "hull".into();
        ship.explmedia = crate::class::EXPLMEDIA_SHIP;
        classes.push(ship);
        let hull = classes.len() as u16 - 1;
        let mut w = World::new(1, Map::open(64, 64), classes);
        let at = V2::new(Fx::from_num(20), Fx::from_num(20));
        let trg_id = w.spawn(1, scenario::CLASS_PIKEMAN, at);
        let bystander = w.spawn(1, hull, at + V2::new(Fx::from_num(3) / 10, Fx::ZERO));
        w.step(&[]);
        let hp_before = w.unit(bystander).unwrap().hp;
        let media = do_round_damage(
            &mut w,
            at,
            Fx::from_num(65) / 100,
            10,
            None,
            Some(Target::Unit(trg_id)),
            crate::class::KIND_CANNONBALL,
        );
        assert_eq!(
            media,
            crate::class::EXPLMEDIA_SHIP,
            "бystander с explmedia=ship задал среду взрыва"
        );
        assert!(w.unit(bystander).unwrap().hp < hp_before);
    }

    /// Правило 4 (кирпич N-K95): цель `trg` НЕ исключается из площадного
    /// цикла заранее (`miscext2.script:591-593`) — она проходит геометрию и
    /// отдаёт `explmedia`, и только после этого отсекается от повторного
    /// урона (у неё уже будет прямой удар в `DoExplode`, за пределами
    /// `do_round_damage`). До этого кирпича цель пропускалась целиком, и её
    /// `explmedia` терялся.
    #[test]
    fn target_contributes_explmedia_but_is_not_hit_twice() {
        let mut classes = scenario::m1_classes();
        let mut ship = classes[scenario::CLASS_PIKEMAN as usize].clone();
        ship.sid = "hull".into();
        ship.explmedia = crate::class::EXPLMEDIA_SHIP;
        classes.push(ship);
        let hull = classes.len() as u16 - 1;
        let mut w = World::new(1, Map::open(64, 64), classes);
        let at = V2::new(Fx::from_num(20), Fx::from_num(20));
        let trg_id = w.spawn(1, hull, at);
        w.step(&[]);
        let hp_before = w.unit(trg_id).unwrap().hp;
        let media = do_round_damage(
            &mut w,
            at,
            Fx::from_num(65) / 100,
            10,
            None,
            Some(Target::Unit(trg_id)),
            crate::class::KIND_CANNONBALL,
        );
        assert_eq!(
            media,
            crate::class::EXPLMEDIA_SHIP,
            "цель отдала свой explmedia"
        );
        assert_eq!(
            w.unit(trg_id).unwrap().hp,
            hp_before,
            "площадной цикл цель не бьёт — это дело прямого удара"
        );
    }

    /// Правило 3 (кирпич N-K95): радиус выборки кандидатов —
    /// `r + cMaxExplMediaR` (4.21875 тайла, `miscext2.script:565, 574`) для
    /// всех взрывов, КРОМЕ стрелы, у которой он голый `r` (`:572`), а не
    /// `r + 1` какой-либо кандидатской `explradius`. Кандидат с
    /// `explradius = 4` тайла (заведомо больше любого настоящего в поставке)
    /// на дистанции `r + 3.9` найден пушечным взрывом и не найден стрелой.
    #[test]
    fn candidate_search_radius_matches_the_cmaxexplmediar_constant() {
        assert_eq!(
            max_expl_media_radius(),
            Fx::from_num(135) / Fx::from_num(32)
        );
        let mut classes = scenario::m1_classes();
        let mut giant = classes[scenario::CLASS_PIKEMAN as usize].clone();
        giant.sid = "giant_hull".into();
        giant.explradius = Fx::from_num(4);
        classes.push(giant);
        let giant_cls = classes.len() as u16 - 1;
        let mut w = World::new(1, Map::open(64, 64), classes);
        let at = V2::new(Fx::from_num(30), Fx::from_num(30));
        let r = Fx::from_num(1) / 10;
        let off = r + Fx::from_num(39) / 10; // r + 3.9 < r + explradius(4) и < r + 4.21875
        let far = w.spawn(1, giant_cls, at + V2::new(off, Fx::ZERO));
        w.step(&[]);
        let hp_before = w.unit(far).unwrap().hp;
        do_round_damage(&mut w, at, r, 10, None, None, crate::class::KIND_CANNONBALL);
        assert!(
            w.unit(far).unwrap().hp < hp_before,
            "пушечный взрыв достаёт кандидата на r+3.9 через r+cMaxExplMediaR"
        );
        let hp_before = w.unit(far).unwrap().hp;
        do_round_damage(&mut w, at, r, 10, None, None, crate::class::KIND_ARROW);
        assert_eq!(
            w.unit(far).unwrap().hp,
            hp_before,
            "у стрелы радиус выборки голый r, кандидат вне досягаемости"
        );
    }

    /// Каталог из нескольких типов под ветвление `DoExplodeCustom`: заполнены
    /// только поля, от которых зависит выбор ветки.
    fn wt(
        sid: &str,
        damage: i32,
        propagation: crate::weapon::Propagation,
        childs: Vec<u16>,
    ) -> crate::weapon::WeaponType {
        crate::weapon::WeaponType {
            sid: sid.into(),
            damage,
            radius: Fx::ZERO,
            gravity: Fx::ZERO,
            propagation,
            phys: Fx::ZERO,
            life: crate::weapon::Life::PlayOnce,
            use_owner_damage: false,
            check_friend_on_line: true,
            sync: Vec::new(),
            child_min: 1,
            child_max: 1,
            childs,
            custom: Vec::new(),
        }
    }

    /// Мир с одним пикинёром в точке взрыва и подменённым каталогом.
    fn one_target(weapons: Vec<crate::weapon::WeaponType>) -> (World, V2, Target) {
        let mut w = World::new(1, Map::open(64, 64), scenario::m1_classes());
        w.weapons = weapons;
        let at = V2::new(Fx::from_num(20), Fx::from_num(20));
        let id = w.spawn(1, scenario::CLASS_PIKEMAN, at);
        (w, at, Target::Unit(id))
    }

    /// Мир для «пробоя» (кирпич N-K97): казарма 4×4 полуклетки игрока 1 в
    /// (20, 20), пикинёр-стрелок игрока 0 в (5, 20), каталог: 1 — «ядро»
    /// (`angle`, урон 100, бесконечная жизнь, коллизия есть).
    fn ball_world() -> (World, BuildingId, Target) {
        let mut w = World::new(2, Map::open(64, 64), scenario::m1_classes());
        w.building_classes = vec![crate::building::BuildingClass::simple(
            "bar",
            1000,
            crate::building::Footprint::rect(4, 4),
        )];
        let ball = crate::weapon::WeaponType {
            sid: "BALL".into(),
            damage: 100,
            radius: Fx::ZERO,
            gravity: Fx::from_num(15) / 4,
            propagation: crate::weapon::Propagation::Angle,
            phys: Fx::from_num(10),
            life: crate::weapon::Life::Infinite,
            use_owner_damage: false,
            check_friend_on_line: true,
            sync: Vec::new(),
            child_min: 0,
            child_max: 0,
            childs: Vec::new(),
            custom: Vec::new(),
        };
        w.weapons = vec![wt("", 0, crate::weapon::Propagation::Stand, vec![]), ball];
        let b = w
            .place_building(1, 0, V2::new(Fx::from_num(20), Fx::from_num(20)))
            .unwrap();
        let gun = w.spawn(
            0,
            scenario::CLASS_PIKEMAN,
            V2::new(Fx::from_num(5), Fx::from_num(20)),
        );
        (w, b, Target::Unit(gun))
    }

    /// Прогнать мир, пока живы снаряды; вернуть число тиков.
    fn fly(w: &mut World) -> u32 {
        let mut n = 0;
        while alive(w) > 0 {
            w.step(&[]);
            n += 1;
            assert!(n < 400, "снаряд не взорвался");
        }
        n
    }

    fn ridge_shot(weapon: u16, peak: i32, height: i32) -> World {
        let mut w = World::new(7, Map::open(32, 32), scenario::m1_classes());
        let from = V2::from_int(2, 5);
        let aim = V2::from_int(14, 5);
        let gun = w.spawn(0, scenario::CLASS_PIKEMAN, from);
        let target = w.spawn(1, scenario::CLASS_PIKEMAN, aim);
        w.units[target.index as usize].search_enemy = false;
        w.map.set_height(peak, 5, Fx::from_num(height));
        launch(
            &mut w,
            weapon,
            Target::Unit(gun),
            0,
            100,
            crate::class::KIND_CANNONBALL,
            from.into(),
            aim,
            Some(Target::Unit(target)),
            0,
        );
        w
    }

    #[test]
    fn ridge_fire_artillery_uses_real_shot_points() {
        use crate::classgen::{self, SpecDb};
        use crate::weapon::*;
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/units.ron");
        if !path.exists() {
            eprintln!("ПРОПУСК: отсутствует extracted/units.ron");
            return;
        }
        let spec = SpecDb::load(&path).unwrap();
        let classes = classgen::build(&spec);
        for (sid, slot, height, expected) in [
            ("cannon", 0, "0.5625", &[W_NUCL2P][..]),
            (
                "cannon",
                1,
                "0.5625",
                &[W_PUSSTRELAPUS, W_PUSSTRELA1PUS, W_PUSSTRELA2PUS],
            ),
            ("howitzer", 0, "0.7125", &[W_NUCL3M]),
            ("mortar", 0, "0.4375", &[W_NUCL3MONONEW]),
        ] {
            let class = classgen::class_index(&classes, sid).unwrap();
            let wp = &classes[class as usize].slots()[slot];
            let mut w = World::new(7, Map::open(64, 64), classes.clone());
            let from = V2::from_int(8, 8);
            let gun = w.spawn(0, class, from);
            w.map.set_height(8, 8, Fx::from_num(3));
            let aim = from + V2::from_int(if slot == 1 { 7 } else { 26 }, 0);
            fire(
                &mut w,
                wp.weapon_type,
                Target::Unit(gun),
                0,
                wp.damage,
                wp.kind,
                Fx::ZERO,
                from,
                (aim, None),
                None,
            );
            for &id in expected {
                let p = w.projectiles.iter().find(|p| p.weapon == id).unwrap();
                assert_eq!(p.start_y, Fx::from_num(3) + Fx::lit(height), "{sid} {id}");
                assert_eq!(p.height_at(&w.weapons, Fx::ZERO), p.start_y);
                assert_eq!(p.dest_y, if slot == 1 { Fx::lit("0.15") } else { Fx::ZERO });
            }
        }
    }

    #[test]
    fn ridge_fire_low_and_high_arcs_use_absolute_heights() {
        use crate::weapon::*;
        for (weapon, peak, blocked) in [
            (W_NUCL2P, 3, true),
            (W_NUCL3M, 3, false),
            (W_NUCL3MONONEW, 3, false),
            (W_NUCL3M, 10, true),
            (W_NUCL3MONONEW, 10, true),
            (W_NUCL2P, 10, true),
            (W_STRELA, 3, true),
        ] {
            let mut w = ridge_shot(weapon, 8, peak);
            let hp = w.units[1].hp;
            let p = &w.projectiles[0];
            assert_eq!(p.height_at(&w.weapons, Fx::ZERO), p.start_y);
            assert_eq!(p.height_at(&w.weapons, Fx::ONE), p.dest_y);
            w.step(&[]);
            let mut restored = crate::snapshot::load(&crate::snapshot::save(&w).unwrap()).unwrap();
            loop {
                if let Some(hit) = w
                    .projectile_impacts
                    .iter()
                    .find(|hit| hit.source == Some((0, 0)))
                {
                    if blocked {
                        assert!(
                            hit.at.x >= Fx::from_num(7) && hit.at.x < Fx::from_num(8),
                            "{weapon}"
                        );
                        assert_eq!(w.units[1].hp, hp);
                    } else {
                        assert_eq!(hit.at, V2::from_int(14, 5));
                    }
                    break;
                }
                assert!(w.tick < 200);
                w.step(&[]);
                restored.step(&[]);
            }
            assert_eq!(
                crate::snapshot::state_hash(&w),
                crate::snapshot::state_hash(&restored)
            );
        }
    }

    #[test]
    fn ridge_fire_short_fuse_checks_only_travelled_distance() {
        use crate::weapon::W_PUSSTRELA;
        for peak in [3, 8] {
            let mut w = ridge_shot(W_PUSSTRELA, peak, 3);
            // Штатная картечь получает точку без цели. При раннем
            // столкновении проверяем также очистку сохранённого ID.
            if peak == 8 {
                w.projectiles[0].target = None;
            }
            let p = &w.projectiles[0];
            let burst = p.burst(&w.weapons);
            assert!(p.height_at(&w.weapons, Fx::ONE) > p.dest_y);
            let hp = w.units[1].hp;
            fly(&mut w);
            let hit = w
                .projectile_impacts
                .iter()
                .find(|hit| hit.source == Some((0, 0)))
                .unwrap();
            if peak == 3 {
                assert!(hit.at.x < Fx::from_num(3));
            } else {
                assert_eq!(hit.at, burst);
            }
            assert_eq!(w.units[1].hp, hp);
        }
    }

    #[test]
    fn ridge_fire_first_contact_wins_against_a_building() {
        for peak in [19, 20] {
            let (mut w, b, gun) = ball_world();
            w.map.set_height(peak, 20, Fx::from_num(2));
            let from = V2::from_int(5, 20);
            let aim = V2::from_int(30, 20);
            fire(
                &mut w,
                1,
                gun,
                0,
                0,
                crate::class::KIND_CANNONBALL,
                Fx::ZERO,
                from,
                (aim, None),
                Some(Target::Building(b)),
            );
            fly(&mut w);
            let hit = w.projectile_impacts[0].at;
            if peak == 19 {
                assert!(hit.x < Fx::from_num(19));
                assert_eq!(w.buildings[b.index as usize].hp, 1000);
            } else {
                assert!((hit.x - Fx::from_num(19)).abs() <= Fx::DELTA);
                assert_eq!(w.buildings[b.index as usize].hp, 900);
            }
        }
    }

    /// Ядро без `trg` (`onaclanimationreachedattack.inc:100-103` ставит цель
    /// только `buseownerdamage`) летит в футпринт здания: `_weapon_OnCollide`
    /// делает здание целью (`weapon.script:1257`), `Nothing` втыкает ядро в
    /// кромку (`nothing.inc:112-115`) РАНЬШЕ точки прицеливания, и здание
    /// получает прямой урон (`doexplode.inc:84-87`). До кирпича N-K97 ядро
    /// пушки зданию урона не наносило вовсе: площадь здания не задевает
    /// (`miscext2.script:589`), а цели не было.
    #[test]
    fn cannonball_sticks_into_the_building_and_hits_it() {
        let (mut w, b, gun) = ball_world();
        let from = V2::new(Fx::from_num(5), Fx::from_num(20));
        let aim = V2::new(Fx::from_num(20), Fx::from_num(20));
        let full = w.weapons[1].flight_ticks((aim - from).len());
        fire(
            &mut w,
            1,
            gun,
            0,
            0,
            crate::class::KIND_CANNONBALL,
            Fx::ZERO,
            from,
            (aim, None),
            None,
        );
        let ticks = fly(&mut w);
        assert_eq!(w.buildings[b.index as usize].hp, 900, "прямой урон 100");
        let [hit] = w.projectile_impacts.as_slice() else {
            panic!("ожидался один разрыв");
        };
        assert_eq!(hit.source, Some((0, 0)));
        assert_eq!(hit.weapon, 1);
        assert_eq!(hit.media, crate::class::EXPLMEDIA_BUILDING);
        assert!(from.x < hit.at.x && hit.at.x < aim.x);
        assert_eq!(hit.at.y, aim.y);
        // Без «пробоя» взрыв пришёлся бы на тик `full + 1` (взрыватель
        // дотикал до нуля, взрыв — следующим тиком); воткнувшееся ядро
        // рвётся на шаге через кромку, то есть раньше.
        assert!(
            ticks <= full,
            "воткнулось не позже приземления: {ticks} vs {full}"
        );

        // Точка взрыва за футпринтом (мимо) — тела под ней нет, урона нет,
        // полёт полный.
        let (mut w, b, gun) = ball_world();
        let miss = V2::new(Fx::from_num(26), Fx::from_num(20));
        let miss_full = w.weapons[1].flight_ticks((miss - from).len());
        fire(
            &mut w,
            1,
            gun,
            0,
            0,
            crate::class::KIND_CANNONBALL,
            Fx::ZERO,
            from,
            (miss, None),
            None,
        );
        assert_eq!(fly(&mut w), miss_full + 1);
        assert_eq!(w.buildings[b.index as usize].hp, 1000);
        assert_eq!(w.projectile_impacts[0].at, miss);
        assert_eq!(w.projectile_impacts[0].media, crate::class::EXPLMEDIA_GRASS);
    }

    #[test]
    fn impacts_keep_generation_and_last_one_tick_across_snapshots() {
        use crate::snapshot::{load, save, state_hash};
        let (mut w, _, gun) = ball_world();
        let from = V2::new(Fx::from_num(5), Fx::from_num(20));
        let at = V2::new(Fx::from_num(8), from.y);
        for generation in 0..2 {
            fire(
                &mut w,
                1,
                gun,
                0,
                0,
                crate::class::KIND_CANNONBALL,
                Fx::ZERO,
                from,
                (at, None),
                None,
            );
            fly(&mut w);
            assert_eq!(w.projectile_impacts.len(), 1);
            assert_eq!(w.projectile_impacts[0].source, Some((0, generation)));
        }
        let mut restored = load(&save(&w).unwrap()).unwrap();
        assert_eq!(restored.projectile_impacts, w.projectile_impacts);
        assert_eq!(state_hash(&restored), state_hash(&w));
        w.projectile_impacts.clear();
        assert_ne!(state_hash(&restored), state_hash(&w));
        w.step(&[]);
        restored.step(&[]);
        assert!(restored.projectile_impacts.is_empty());
        assert_eq!(state_hash(&restored), state_hash(&w));
    }

    #[test]
    fn immediate_impacts_keep_tag_independent_of_media_and_skip_custom() {
        use crate::class::{EXPLMEDIA_BUILDING, KIND_NONE};
        use crate::map::{Layer, TAG_TERRAIN};
        let (mut w, b, _) = ball_world();
        let at = V2::new(Fx::from_num(8), Fx::from_num(8));
        // Смежная полуклетка в радиусе 1. Цель задаёт среду независимо от тега.
        w.map.set_tag(17, 16, Layer::Units, TAG_TERRAIN);
        w.weapons[1].use_owner_damage = true;
        let trg = Some(Target::Building(b));
        explode_at(&mut w, None, 1, None, 0, 0, KIND_NONE, at, trg, 0);
        explode_custom(&mut w, 1, None, 0, 0, KIND_NONE, at, trg, 0);
        assert_eq!(
            w.projectile_impacts,
            [ProjectileImpact {
                source: None,
                weapon: 1,
                at,
                media: EXPLMEDIA_BUILDING,
                collision_tag: TAG_TERRAIN,
            }]
        );
    }

    /// Мир для дуг (кирпич N-K142): СТЕНА игрока 1 поперёк траектории в
    /// (12, 20), высотой `Y −0.50…1.05` (`eurswa.prop:39`, `:42`), стрелок
    /// игрока 0 в (5, 20), каталог оружия — настоящий
    /// ([`crate::weapon::catalog`]).
    fn wall_world() -> (World, BuildingId, Target) {
        let mut w = World::new(2, Map::open(64, 64), scenario::m1_classes());
        let mut wall = crate::building::BuildingClass::simple(
            "eurswa",
            1000,
            crate::building::Footprint::rect(2, 2),
        );
        wall.bwall = true;
        // `eurswa.prop:39`, `:42` — секция `collisionmeshproperty`
        // европейской стены: `Y −0.50…1.05`.
        wall.aabb_y = [-Fx::ONE / 2, Fx::from_num(105) / 100];
        w.building_classes = vec![wall];
        w.weapons = crate::weapon::catalog();
        let b = w
            .place_building(1, 0, V2::new(Fx::from_num(12), Fx::from_num(20)))
            .unwrap();
        let gun = w.spawn(
            0,
            scenario::CLASS_PIKEMAN,
            V2::new(Fx::from_num(5), Fx::from_num(20)),
        );
        (w, b, Target::Unit(gun))
    }

    /// ЯДРО В СТЕНУ НА ПУТИ / БОМБА ЧЕРЕЗ СТЕНУ — кирпич N-K142.
    ///
    /// Оба выстрела идут из (5, 20) в (30, 20) мимо стены игрока 1 в
    /// (12, 20); разный у них только угол бросания:
    ///
    /// * ядро пушки `NUCL2P` — `angle 10°` (`weapon.script:324`), апогей
    ///   `25·tan10°/4 = 1.10` тайла, у стены (доля пути 0.26) высота 0.85 —
    ///   НИЖЕ верха стены `1.05`, значит `_weapon_OnCollide` даёт цель, а
    ///   `Nothing` втыкает ядро в стену (`nothing.inc:112-115`) и она
    ///   получает 340 прямого урона;
    /// * бомба гаубицы `NUCL3M` — `angle 55°` (`:327`), апогей
    ///   `25·tan55°/4 = 8.93`, у стены высота 6.87 — стена проходит под ней,
    ///   столкновения нет, бомба долетает до точки прицеливания.
    ///
    /// До кирпича обе дуги вели себя одинаково: «пробой» смотрел только тело
    /// ПОД точкой взрыва, и стену поперёк пути оба снаряда пролетали.
    #[test]
    fn flat_ball_hits_the_wall_on_its_path_and_the_steep_bomb_flies_over() {
        let from = V2::new(Fx::from_num(5), Fx::from_num(20));
        let aim = V2::new(Fx::from_num(30), Fx::from_num(20));
        let dist = (aim - from).len();

        // Числа дуги — из каталога, без магии в тесте.
        let cat = crate::weapon::catalog();
        let flat = &cat[crate::weapon::W_NUCL2P as usize];
        let steep = &cat[crate::weapon::W_NUCL3M as usize];
        assert_eq!(flat.phys, Fx::from_num(10), "NUCL2P: угол 10°");
        assert_eq!(steep.phys, Fx::from_num(55), "NUCL3M: угол 55°");
        // Высота У СТЕНЫ: ближняя кромка в 6.5 тайла от ствола из 25, то
        // есть на 26 % полёта.
        let top = Fx::from_num(105) / 100;
        let at_wall = |wt: &crate::weapon::WeaponType| {
            wt.height_at(dist, wt.full_flight_ticks(dist) * 26 / 100)
        };
        assert!(
            at_wall(flat) < top,
            "пологая дуга у стены ниже её верха: {}",
            at_wall(flat)
        );
        assert!(
            at_wall(steep) > top * 4,
            "крутая проходит много выше: {}",
            at_wall(steep)
        );

        let (mut w, b, gun) = wall_world();
        let full = w.weapons[crate::weapon::W_NUCL2P as usize].flight_ticks(dist);
        launch(
            &mut w,
            crate::weapon::W_NUCL2P,
            gun,
            0,
            0,
            crate::class::KIND_CANNONBALL,
            from.into(),
            aim,
            None,
            0,
        );
        let ticks = fly(&mut w);
        // Прямой удар — 340 (`weapon.script:324`), сверху ещё сколько-то от
        // потомков `customexplosions[building]`, которые рождаются вплотную к
        // стене и втыкаются в неё тем же правилом.
        assert!(
            w.buildings[b.index as usize].hp <= 660,
            "ядро воткнулось в стену: не меньше 340 урона, а вышло {}",
            1000 - w.buildings[b.index as usize].hp
        );
        assert!(ticks < full, "взрыв раньше приземления: {ticks} vs {full}");

        let (mut w, b, gun) = wall_world();
        launch(
            &mut w,
            crate::weapon::W_NUCL3M,
            gun,
            0,
            0,
            crate::class::KIND_CANNONBALL,
            from.into(),
            aim,
            None,
            0,
        );
        fly(&mut w);
        assert_eq!(
            w.buildings[b.index as usize].hp, 1000,
            "бомба прошла над стеной и стену не тронула"
        );
    }

    /// Та же стена, но целятся В НЕЁ: крутая дуга входит в короб СВЕРХУ, то
    /// есть бьёт в крышу, а не в кромку (`nothing.inc:56` — луч по объёму
    /// цели, а не по её контуру). Проверяется точкой взрыва: у пологого ядра
    /// она лежит на ближней кромке `x = 11.5`, у бомбы — за кромкой, ближе к
    /// центру короба.
    #[test]
    fn the_steep_bomb_enters_the_wall_through_the_roof() {
        let from = V2::new(Fx::from_num(5), Fx::from_num(20));
        let aim = V2::new(Fx::from_num(12), Fx::from_num(20));
        let edge = Fx::from_num(23) / 2; // ближняя кромка стены 2×2 полуклетки
        let burst = |weapon: u16| {
            let (mut w, _, gun) = wall_world();
            launch(
                &mut w,
                weapon,
                gun,
                0,
                0,
                crate::class::KIND_CANNONBALL,
                from.into(),
                aim,
                None,
                0,
            );
            // Ловим точку последнего живого снаряда перед взрывом.
            let mut last = from;
            while alive(&w) > 0 {
                let i = (0..w.projectiles.len())
                    .find(|i| w.projectiles[*i].alive)
                    .unwrap();
                let p = &w.projectiles[i];
                let wt = &w.weapons[p.weapon as usize];
                let b = p.burst(&w.weapons);
                let total = wt.flight_ticks((b - p.start).len());
                last = tick_segment(p, total, b).1;
                w.step(&[]);
            }
            last
        };
        let flat = burst(crate::weapon::W_NUCL2P);
        let steep = burst(crate::weapon::W_NUCL3M);
        assert!(
            flat.x <= edge + Fx::ONE / 4,
            "пологое ядро втыкается в кромку: {}",
            flat.x
        );
        assert!(
            steep.x > flat.x,
            "крутая бомба входит глубже — через крышу: {} vs {}",
            steep.x,
            flat.x
        );
    }

    /// Сброс ложной цели (`doexplode.inc:31-53`): ядро с целью-зданием,
    /// лёгшее в чистом поле (тег не `building`/`wall`, столкнувшихся тел
    /// нет), цель теряет — прямого урона нет. Баг `bexists` (`:35`): любое
    /// тело у точки падения (чужой пехотинец в четверти тайла) оставляет
    /// цель, и здание за двадцать тайлов получает удар. Без коллизии
    /// (`STRELA`, `weapon.script:456-463`) сброса нет вовсе.
    #[test]
    fn lost_target_is_dropped_unless_a_body_lies_nearby() {
        let from = V2::new(Fx::from_num(5), Fx::from_num(20));
        let field = V2::new(Fx::from_num(40), Fx::from_num(40));
        let shot = |w: &mut World, gun: Target, b: BuildingId| {
            launch(
                w,
                1,
                gun,
                0,
                0,
                crate::class::KIND_CANNONBALL,
                from.into(),
                field,
                Some(Target::Building(b)),
                0,
            );
            fly(w);
        };
        let (mut w, b, gun) = ball_world();
        shot(&mut w, gun, b);
        assert_eq!(w.buildings[b.index as usize].hp, 1000, "цель сброшена");

        let (mut w, b, gun) = ball_world();
        w.spawn(
            1,
            scenario::CLASS_PIKEMAN,
            V2::new(field.x + Fx::ONE / 4, field.y),
        );
        shot(&mut w, gun, b);
        assert_eq!(
            w.buildings[b.index as usize].hp, 900,
            "bexists := True (:35)"
        );

        let (mut w, b, gun) = ball_world();
        w.weapons[1].sid = "STRELA".into();
        shot(&mut w, gun, b);
        assert_eq!(
            w.buildings[b.index as usize].hp, 900,
            "без коллизии сброса нет"
        );
    }

    /// Пункт 6 §3.3 спеки: потомок внутри `DoExplodeCustom` бьёт цель с
    /// `weaponkind = gc_obj_weapon_kind_none` (`doexplodecustom.inc:126`,
    /// `:163`), то есть БЕЗ вычета `protection` — в оригинале потому, что
    /// `protection[0]` не заполняет никто (`unit.script:510-518`), у нас
    /// потому, что [`crate::class::KIND_NONE`] лежит вне столбцов защиты.
    #[test]
    fn child_of_doexplodecustom_ignores_protection() {
        use crate::class::{protection_of, KIND_CANNONBALL};
        // 1 — «держатель» (slightup, цель не бьёт), 2 — его потомок.
        let (mut w, at, trg) = one_target(vec![
            wt("", 0, Propagation::Stand, Vec::new()),
            wt("HOLDER", 0, Propagation::SlightUp, vec![2]),
            wt("CHILD", 100, Propagation::Angle, Vec::new()),
        ]);
        let cls = &w.classes[scenario::CLASS_PIKEMAN as usize];
        let armour = protection_of(&cls.protection, KIND_CANNONBALL);
        assert!(
            armour > 0,
            "у пикинёра есть защита от ядра — иначе нечего проверять"
        );
        let hp = w
            .unit(match trg {
                Target::Unit(id) => id,
                _ => unreachable!(),
            })
            .unwrap()
            .hp;
        // Стрелок бил ядром: если бы вид урона дожил до потомка, вычлось бы
        // `armour`.
        explode_custom(&mut w, 1, None, 0, 0, KIND_CANNONBALL, at, Some(trg), 0);
        let Target::Unit(id) = trg else {
            unreachable!()
        };
        assert_eq!(
            hp - w.unit(id).unwrap().hp,
            100,
            "урон потомка идёт с weaponkind = none: {armour} брони не вычтено"
        );
    }

    /// Пункт 6 §3.3, вторая половина: рекурсия обрывается на глубине 1.
    /// `DoExplode` при живой цели уводит осколок в `DoExplodeCustom`
    /// (`doexplode.inc:187-188`), а тот второго `DoExplodeCustom` уже НЕ
    /// запускает — бьёт цель напрямую (`doexplodecustom.inc:163`), поэтому
    /// потомок потомка не рождается вовсе.
    #[test]
    fn doexplodecustom_does_not_recurse_deeper_than_one() {
        use crate::class::KIND_CANNONBALL;
        // 1 → 2 → 3 → 4; урон несут только 3 (50) и 4 (7).
        let (mut w, at, trg) = one_target(vec![
            wt("", 0, Propagation::Stand, Vec::new()),
            wt("PARENT", 0, Propagation::SlightUp, vec![2]),
            wt("C1", 0, Propagation::Angle, vec![3]),
            wt("C2", 50, Propagation::Angle, vec![4]),
            wt("C3", 7, Propagation::Angle, Vec::new()),
        ]);
        let Target::Unit(id) = trg else {
            unreachable!()
        };
        let hp = w.unit(id).unwrap().hp;
        explode_at(
            &mut w,
            None,
            1,
            None,
            0,
            0,
            KIND_CANNONBALL,
            at,
            Some(trg),
            0,
        );
        assert_eq!(
            hp - w.unit(id).unwrap().hp,
            50,
            "50 от C2 и ни одного удара C3: DoExplodeCustom второй раз не зовётся"
        );
        assert_eq!(
            alive(&w),
            0,
            "цель жива и потомки targetable — объектов-снарядов не рождается"
        );
    }

    /// Плотный ковёр пикинёров с шагом 0.25 тайла в квадрате ±`half` вокруг
    /// точки: каждая отложенная точка (потолок площади = 1) обязана кого-то
    /// задеть, и промахнуться мимо ковра невозможно.
    fn carpet(w: &mut World, at: V2, half: i64) {
        let step = Fx::ONE / 4;
        let n = half * 4;
        for iy in -n..=n {
            for ix in -n..=n {
                let p = V2::new(at.x + step * ix, at.y + step * iy);
                w.spawn(1, scenario::CLASS_PIKEMAN, p);
            }
        }
    }

    /// Осколочная ветвь гаубицы (`weapon.script:562`): `SMALL` роняет 10..30
    /// отложенных точек по 100 урона (`_misc_ProjSimulatePoint`,
    /// miscext2.script:641-728). В тик взрыва точки НЕ бьют — они лежат в
    /// кольце со сроком 6…13 тиков (`mintime = 0.275`, `maxtime = 0.64`,
    /// `:703-704`, при 20 Гц) и смещением не дальше `1.3` тайла (`:706`);
    /// после срока каждая бьёт ровно как `_misc_DoRoundDamage(…, True)`:
    /// не более одного (потолок `floor(1+(0.28125/0.35)²) = 1`), на 100 и
    /// без вычета `protection` (`weaponkind = none`, `:622`).
    #[test]
    fn simulate_points_are_deferred_and_scattered() {
        let at = V2::new(Fx::from_num(16), Fx::from_num(16));
        let max_dst = Fx::from_num(13) / 10;
        let mut hits = Vec::new();
        for seed in 0..12u64 {
            let mut w = World::new(seed, Map::open(32, 32), scenario::m1_classes());
            carpet(&mut w, at, 3);
            w.step(&[]);
            let t0 = w.tick;
            explode_at(
                &mut w,
                None,
                crate::weapon::W_SMALL,
                None,
                0,
                0,
                crate::class::KIND_NONE,
                at,
                None,
                0,
            );
            let n = w.simulate_points.slots.len();
            assert!((10..=30).contains(&n), "в кольце {n} точек — не 10..30");
            assert_eq!(w.simulate_points.cur as usize, n, "curind := ind+1 (:726)");
            for (i, p) in &w.simulate_points.slots {
                assert!((*i as usize) < n);
                assert_eq!(p.weapon, crate::weapon::W_POINTOTVZRIV);
                let d = (p.at - at).len();
                assert!(d <= max_dst, "смещение {d} дальше 1.3 тайла");
                let dt = p.fire_tick - t0;
                assert!((6..=13).contains(&dt), "срок {dt} тиков вне 6..13");
            }
            // В тик взрыва задет ТОЛЬКО взрыв самой `SMALL` — 10 урона в
            // 0.1875 тайла (weapon.script:376): ни одной сотни.
            assert!(
                w.units.iter().all(|u| u.hp == 90 || u.hp == 80),
                "отложенная точка ударила в тик взрыва"
            );
            // Взрыв «принадлежит» тику `t0` (он ещё не отработан), поздняя
            // точка бьёт в тик `t0 + 13`, то есть на четырнадцатом шаге;
            // после него кольцо пусто, и каждая точка отработала: пикинёр
            // (90 hp) гибнет от одной.
            for _ in 0..14 {
                w.step(&[]);
            }
            assert!(w.simulate_points.slots.is_empty(), "точки не отработали");
            let mut damaged = 0;
            for u in &w.units {
                if u.hp == 90 || u.hp == 80 {
                    continue;
                }
                let d = (u.pos - at).len();
                let reach = max_dst + w.weapons[crate::weapon::W_POINTOTVZRIV as usize].radius;
                assert!(d <= reach, "осколок лёг в {d} тайлах, предел {reach}");
                assert!(u.hp <= 90 - 100, "точка обязана бить на 100: {}", u.hp);
                damaged += 1;
            }
            assert!(
                damaged >= 1 && damaged <= n,
                "задето {damaged} при {n} точках"
            );
            hits.push(n);
        }
        // Число осколков РАЗЫГРЫВАЕТСЯ: одинаковым оно быть не может.
        assert!(
            hits.iter().any(|h| *h != hits[0]),
            "счётчик осколков не зависит от ГПСЧ: {hits:?}"
        );
    }

    /// `:700-701` — занятый слот кольца бьёт НЕМЕДЛЕННО, не дожидаясь своего
    /// срока, и уступает место новой точке.
    #[test]
    fn occupied_slot_fires_immediately() {
        let (mut w, at, victim) = one_target(crate::weapon::catalog());
        w.step(&[]);
        let hp = w.unit(victim.unit().unwrap()).unwrap().hp;
        let slot = 7u16;
        w.simulate_points.cur = slot;
        w.simulate_points.slots.insert(
            slot,
            SimulatePoint {
                weapon: crate::weapon::W_POINTOTVZRIV,
                owner: None,
                at,
                fire_tick: w.tick + 1000,
            },
        );
        let far = at + V2::new(Fx::from_num(10), Fx::ZERO);
        simulate_point(&mut w, crate::weapon::W_POINTOTVZRIV, None, far);
        assert_eq!(w.unit(victim.unit().unwrap()).unwrap().hp, hp - 100);
        let p = &w.simulate_points.slots[&slot];
        assert!(
            (p.at - far).len() <= Fx::from_num(13) / 10,
            "слот не переписан"
        );
        assert_eq!(w.simulate_points.cur, slot + 1);
    }

    /// `:697-698` — `ind := newind mod (gc_MaxProjSimulatePoints-1)` только
    /// при `newind > 2047`: 2047 остаётся 2047, а 2048 даёт 1 (не 0).
    #[test]
    fn ring_index_wraps_modulo_2047() {
        let mut w = World::new(5, Map::open(8, 8), scenario::m1_classes());
        let at = V2::new(Fx::from_num(4), Fx::from_num(4));
        w.simulate_points.cur = 2047;
        simulate_point(&mut w, crate::weapon::W_POINTOTVZRIV, None, at);
        assert!(w.simulate_points.slots.contains_key(&2047));
        assert_eq!(w.simulate_points.cur, 2048);
        simulate_point(&mut w, crate::weapon::W_POINTOTVZRIV, None, at);
        assert!(
            w.simulate_points.slots.contains_key(&1),
            "2048 mod 2047 = 1"
        );
        assert!(!w.simulate_points.slots.contains_key(&0));
        assert_eq!(w.simulate_points.cur, 2);
        // Кольцо — состояние мира: попадает в снапшот и хэш.
        let bytes = crate::snapshot::save(&w).unwrap();
        let back = crate::snapshot::load(&bytes).unwrap();
        assert_eq!(back.simulate_points, w.simulate_points);
    }

    /// `:707-711`: `rnd` всегда в `[0, 1]`, центр 0.36, фактическое σ —
    /// 0.2125 (параметр 0.425 делится на два в `RandomGaussExt`, `:693`):
    /// в полосе ±σ лежит около 68 % бросков. Перенос `rnd < 0 → 1 + rnd`
    /// (`:708`) уносит ≈4.5 % массы (хвост ниже −1.69σ) к единице, поэтому
    /// СРЕДНЕЕ выше центра — около 0.40, и это буквальность, а не дефект.
    #[test]
    fn scatter_roll_is_gaussian_around_0_36() {
        let mut w = World::new(9, Map::open(8, 8), scenario::m1_classes());
        let n = 4000;
        let (mut sum, mut inside, mut wrapped) = (Fx::ZERO, 0, 0);
        let (c, sigma) = (Fx::from_num(36) / 100, Fx::from_num(2125) / 10_000);
        for _ in 0..n {
            let r = scatter_roll(&mut w);
            assert!(r >= Fx::ZERO && r <= Fx::ONE, "rnd = {r}");
            sum += r;
            if (r - c).abs() <= sigma {
                inside += 1;
            }
            if r > Fx::from_num(9) / 10 {
                wrapped += 1;
            }
        }
        let mean = sum / n;
        let (lo, hi) = (Fx::from_num(38) / 100, Fx::from_num(43) / 100);
        assert!(mean > lo && mean < hi, "среднее {mean}");
        let share = inside * 100 / n;
        assert!((62..=74).contains(&share), "в полосе ±σ {share} %");
        let tail = wrapped * 1000 / n;
        assert!((25..=80).contains(&tail), "перенесённый хвост {tail} ‰");
    }

    /// `:712-714`: задержка лежит в `[mintime, maxtime]` = `[0.275, 0.64]` с
    /// для любого `rnd ∈ [0, 1]`, то есть 6…13 тиков при 20 Гц.
    #[test]
    fn scatter_delay_stays_between_mintime_and_maxtime() {
        let mut w = World::new(2, Map::open(8, 8), scenario::m1_classes());
        let (lo, hi) = (Fx::from_num(275) / 1000, Fx::from_num(64) / 100);
        // Q32.32 не хранит 0.275 и 0.64 точно — допуск на округление.
        let eps = Fx::from_bits(1 << 12);
        for k in 0..=100 {
            let rnd = Fx::from_num(k) / 100;
            for _ in 0..20 {
                let d = scatter_delay(&mut w, rnd);
                assert!(d >= lo - eps && d <= hi + eps, "rnd = {rnd}: задержка {d}");
                let ticks = (d * Fx::from_num(crate::TICK_RATE)).ceil().to_num::<u64>();
                assert!((6..=13).contains(&ticks), "{ticks} тиков");
            }
        }
        // При rnd = 1 срок — ровно maxtime.
        assert!((scatter_delay(&mut w, Fx::ONE) - hi).abs() < eps);
    }

    /// Ирвина–Холла с n = 12: матожидание 0, дисперсия 1, носитель [-6, 6].
    #[test]
    fn standard_normal_has_unit_variance() {
        let mut w = World::new(4, Map::open(8, 8), scenario::m1_classes());
        let n = 4000;
        let (mut sum, mut sq) = (Fx::ZERO, Fx::ZERO);
        for _ in 0..n {
            let y = standard_normal(&mut w);
            assert!(y.abs() <= Fx::from_num(6));
            sum += y;
            sq += y * y;
        }
        let mean = sum / n;
        let var = sq / n - mean * mean;
        assert!(mean.abs() < Fx::from_num(5) / 100, "среднее {mean}");
        assert!(
            (var - Fx::ONE).abs() < Fx::from_num(8) / 100,
            "дисперсия {var}"
        );
    }

    /// Ветка `bsimulation = True` (`miscext2.script:568-569`): удар точки
    /// идёт по правилу «не стрела» — `dist < r + explradius(кандидата)`
    /// (`:589`), а окно кандидатов (`r`, `bAddRadius = True`) корпус с
    /// `explradius = 1.5` на 1.2 тайла не теряет. Стрелок из удара исключён,
    /// погибший стрелок — «ничей» урон.
    #[test]
    fn deferred_point_uses_the_non_arrow_hit_rule() {
        let mut classes = scenario::m1_classes();
        let mut ship = classes[scenario::CLASS_PIKEMAN as usize].clone();
        ship.sid = "hull".into();
        ship.maxhp = 10_000;
        ship.explradius = Fx::from_num(3) / 2;
        classes.push(ship);
        let hull = classes.len() as u16 - 1;
        let mut w = World::new(1, Map::open(64, 64), classes);
        w.weapons = crate::weapon::catalog();
        let at = V2::new(Fx::from_num(20), Fx::from_num(20));
        let off = V2::new(Fx::from_num(12) / 10, Fx::ZERO);
        let s = w.spawn(1, hull, at + off);
        let shooter = w.spawn(2, scenario::CLASS_PIKEMAN, at);
        w.step(&[]);
        let hs = w.unit(s).unwrap().hp;
        let hsh = w.unit(shooter).unwrap().hp;
        w.simulate_points.slots.insert(
            0,
            SimulatePoint {
                weapon: crate::weapon::W_POINTOTVZRIV,
                owner: Some(Target::Unit(shooter)),
                at,
                fire_tick: w.tick,
            },
        );
        progress_simulate_points(&mut w);
        assert!(w.simulate_points.slots.is_empty());
        assert_eq!(w.unit(s).unwrap().hp, hs - 100, "1.2 < 0.28125 + 1.5");
        assert_eq!(w.unit(shooter).unwrap().hp, hsh, "стрелок исключён (:583)");
    }

    /// Кирпич N-K98 (§4, §9 п. 15): «чисто визуальные» пыль и брызги в
    /// оригинале НЕСУТ урон — `SMALL` (`weapon.script:376`), `SMALL2`
    /// (`:377`), `SMALL2BLD` (`:378`), `VODABUL` (`:379`), `VODABUL2`
    /// (`:380`) заведены с 10 урона в `_misc_PixelsToTiles(10)` = 0.1875
    /// тайла. Имя эффекта (`cFXImpDust`, `cFXImpWaterLarge/Small`) обманывает:
    /// в сигнатуре `_weapon_AddWeapon` (`weapon.script:39`) урон — параметр
    /// `damage`, пятый позиционный: `(var ind; const weaponsid, fx,
    /// projbasename; damage; radius, gravity; propagation; physvalue, time)`.
    /// В вызовах `:376`-`:380` на этом месте стоит `10`, а не ноль.
    ///
    /// Каталожные числа сторожит `weapon::tests`; здесь проверяется, что они
    /// доезжают до боя: гейт `if (damage>0)` (`doexplode.inc:78`) пропускает
    /// площадной удар, и пикинёр под брызгами теряет ровно 10 hp. Цель НЕ
    /// передаётся — меряется чисто площадной вклад, без прямого удара по
    /// `trg` (`doexplode.inc:84-88`).
    #[test]
    fn dust_and_splashes_really_damage() {
        for weapon in [
            crate::weapon::W_SMALL,
            crate::weapon::W_SMALL2,
            crate::weapon::W_SMALL2BLD,
            crate::weapon::W_VODABUL,
            crate::weapon::W_VODABUL2,
        ] {
            let mut w = World::new(1, Map::open(64, 64), scenario::m1_classes());
            w.weapons = crate::weapon::catalog();
            let at = V2::new(Fx::from_num(20), Fx::from_num(20));
            let victim = w.spawn(1, scenario::CLASS_PIKEMAN, at);
            // Тик — чтобы решётка выборки увидела свежего юнита.
            w.step(&[]);
            let hp = w.unit(victim).unwrap().hp;
            let sid = w.weapons[weapon as usize].sid.clone();
            explode_at(
                &mut w,
                None,
                weapon,
                None,
                0,
                0,
                crate::class::KIND_NONE,
                at,
                None,
                0,
            );
            assert_eq!(
                hp - w.unit(victim).unwrap().hp,
                10,
                "{sid} бьёт на 10 в 0.1875 тайла (weapon.script:376-380)"
            );
        }
    }
}
