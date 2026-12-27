//! «Пробой» здания или корабля летящим снарядом и список столкнувшихся тел
//! (кирпичи N-K97 и N-K142, спека `docs/spec/explosions-and-env.md` §3.1,
//! §3.2 п. 2).
//!
//! Три куска оригинала, которые здесь живут вместе:
//!
//! 1. **`_weapon_OnCollide`** (`lib/weapon.script:1244-1264`, вызов —
//!    `misc/projectile.inc/oncollide.inc:7`): движок сообщил о столкновении
//!    снаряда с телом. Если тело — не стрелок (`:1248`), не текущая цель и
//!    (цели нет ИЛИ у оружия нет `buseownerdamage`) (`:1250`), и это ЗДАНИЕ
//!    любого игрока либо корабль (`explmedia = ship`) ДРУГОГО игрока
//!    (`:1256`, «prevent ships from friendly fire») — тело становится целью
//!    `TProj.trg` (`:1257`). Дальше снаряд уходит в `Nothing`
//!    (`oncollide.inc:10-11`).
//! 2. **`Nothing`** (`misc/projectile.inc/nothing.inc:4-122`): пока цель
//!    среди столкнувшихся тел (`:12-20`) и это здание либо корабль (`:23`),
//!    каждый такт бросается луч по октодереву цели (`OctreeRayCastIntersect`,
//!    `:56`) из точки «позиция минус единичный вектор скорости» (`:43-50`);
//!    если точка пересечения ближе `dst < 2` (`:62-63`) — снаряд ставится в
//!    неё (`:112`), поведение полёта снимается (`:114`) и взрыв идёт сразу
//!    (`OnStopEvent`, `:115`). Исключение (`:25-30`): цель — стена (`bwall`)
//!    игрока, для которого стрелок НЕ враг, а сам стрелок — башня
//!    (`usage = gc_obj_usage_tower`) → выход без остановки.
//! 3. **Сброс ложной цели в `DoExplode`** (`doexplode.inc:31-53`) читает
//!    «есть ли хоть одно столкнувшееся тело» (`:35`) — см.
//!    [`any_body_at`]; сам сброс — в [`crate::projectile`].
//!
//! # Что такое «столкнулся» у оригинала и у нас
//!
//! У снаряда AABB `±0.25` по каждой оси (`misc/projectile.inc/initial.inc:12-13`);
//! у здания — собственный AABB коллизии из `.prop`
//! (`data/objects/buildings/turbar.prop:62-67`: `X −1.65…1.50`, `Y 0.00…1.80`,
//! `Z −2.20…2.10`), у юнита — `±0.25` по X/Z и `−0.1…0.9` по Y
//! (`data/objects/ref/refunit.prop:83-92`, `Detection = True`, `:77`), у
//! корабля — `CustomAABB` (`objcustom.cfg`,
//! [`crate::UnitClass::custom_aabb`]). Всё это трёхмерно и движковое (спека
//! §7 п. 5).
//!
//! Кирпич **N-K142** завёл третью координату (высоту) и здесь, и в данных.
//! Теперь:
//!
//! * **высота снаряда** — парабола
//!   ([`crate::projectile::Projectile::height_at`]), выведенная из тех же `angle`
//!   и `gravity`, из которых уже считалось время полёта: апогей `D·tanθ/4`
//!   для `angle` и `g·T²/8` для `fly`. С M4-ridge-fire дуга проходит над
//!   прямой между абсолютными высотами концов выстрела;
//! * **высота тела** — `[miny, maxy]` его короба
//!   ([`crate::building::BuildingClass::aabb_y`],
//!   [`crate::ray::hull_height`]), плюс высота поверхности под телом;
//! * столкновение проверяется **со всеми телами на шаге тика**, а не только
//!   с тем, под кем лежит точка взрыва: тело ПОПЕРЁК траектории пологий
//!   выстрел останавливает (ядро `angle 10°` в стену), а крутая дуга
//!   (гаубица 55°, мортира 70°) над своей же стеной проходит, потому что на
//!   её высоте короба стены уже нет.
//!
//! Что осталось приближением:
//!
//! * **план короба — габарит ФУТПРИНТА, а не меша**: `.prop` задаёт X/Z в
//!   осях модели, повёрнутых на `DefaultRollAngle`, а маска занятости уже
//!   разложена по осям мира. Тот же выбор, что у `_misc_IsBuildingInRay`
//!   ([`crate::ray`], п. 2 его модуля);
//! * «точка пересечения с октодеревом» (`nothing.inc:56`) — вход отрезка
//!   шага в КОРОБ тела (не раздутый: оригинал ставит снаряд на поверхность
//!   меша, `:112`). Столкновение же считается по короб**у**, раздутому на
//!   `±0.25`, — это два разных события и у оригинала: движку хватает касания
//!   габаритов, чтобы назначить цель, а втыкание идёт отдельным лучом;
//! * порог `dst < 2` (`nothing.inc:63`): точка старта луча — на единичный
//!   вектор позади позиции (`:48-50`), поэтому `dst = 1 + t·|шаг|`, где
//!   `|шаг|` — трёхмерная длина шага (`:43-46` нормируют вектор вместе с
//!   вертикальной скоростью). Луч у нас ограничен шагом тика, а у оригинала
//!   бесконечен: пересечение дальше конца шага мы отложим на такт, оригинал
//!   воткнул бы сразу, если бы попал в `dst < 2`. При 20 тик/с и шаге около
//!   полутайла разница — один такт;
//! * из нескольких тел на одном шаге берётся ПЕРВОЕ ПО ХОДУ полёта. Порядок
//!   списка движка (`GetGameObjectMyCountCollidedObjects`, `:12`) из
//!   скриптов не выводится, а определённость обязательна. Если ближайшее
//!   тело — не текущая цель оружия с `buseownerdamage`, втыкания в этом
//!   такте не будет вовсе (оригинал бросил бы луч по своей цели).

use crate::building::BuildingId;
use crate::class::EXPLMEDIA_SHIP;
use crate::fx::{Fx, V2};
use crate::projectile::Projectile;
use crate::ray::{footprint_aabb, ship_local};
use crate::world::{Target, UnitId, World};

/// Полуразмер AABB снаряда — `±0.25` по каждой оси
/// (`misc/projectile.inc/initial.inc:12-13`, `initialempty.inc:12-13`).
pub(crate) fn projectile_half() -> Fx {
    Fx::ONE / 4
}

/// Порог «луч попал в стену»: `dst < 2` (`nothing.inc:63`).
fn hit_threshold() -> Fx {
    Fx::from_num(2)
}

/// Итог шага снаряда за тик: куда сместилась цель (`_weapon_OnCollide`) и
/// воткнулся ли снаряд (`Nothing`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Step {
    /// `TProj.trg` после `_weapon_OnCollide` — та же, что была, если
    /// столкновения не случилось или тело не подошло.
    pub trg: Option<Target>,
    /// Доля отрезка до точки, в которую снаряд поставлен Nothing
    /// (nothing.inc:112). Сравнивается с долей контакта с землёй.
    pub snap: Option<Fx>,
}

/// Тело, с которым снаряд может столкнуться на шаге тика: здание любого
/// игрока либо корабль. План короба — в мировых осях у здания и в локальных
/// у корпуса; высота — над землёй тела.
struct Body {
    target: Target,
    min: V2,
    max: V2,
    /// `[miny, maxy]` короба коллизии:
    /// [`crate::building::BuildingClass::aabb_y`] у здания,
    /// [`crate::ray::hull_height`] у корпуса.
    y: [Fx; 2],
    /// Владелец тела (`TObj.pl`).
    owner: u8,
    /// Корабль: `explmedia = ship` (`weapon.script:1256`, `nothing.inc:23`).
    ship: bool,
    /// Стена: `objprop.bwall` (`nothing.inc:25`).
    wall: bool,
}

impl Body {
    /// Короб тела как есть — по нему `Nothing` (`nothing.inc:56`) ищет ТОЧКУ
    /// пересечения: оригинал ставит снаряд ровно на поверхность меша
    /// (`:112`), а не на кромку раздутого габарита.
    fn boxed(&self, w: &World) -> ([Fx; 3], [Fx; 3]) {
        let ground = w
            .target_pos(self.target)
            .map_or(Fx::ZERO, |pos| w.map.surface_height_at(pos));
        (
            [self.min.x, self.min.y, self.y[0] + ground],
            [self.max.x, self.max.y, self.y[1] + ground],
        )
    }

    /// Тот же короб, раздутый на полуразмер AABB снаряда
    /// (`initial.inc:12-13`) — по нему движок решает, что СТОЛКНОВЕНИЕ было
    /// (`_weapon_OnCollide`): он пересекает два короба, а мы ведём отрезок
    /// центра снаряда.
    fn inflated(&self, w: &World) -> ([Fx; 3], [Fx; 3]) {
        let h = projectile_half();
        let (min, max) = self.boxed(w);
        (
            [min[0] - h, min[1] - h, min[2] - h],
            [max[0] + h, max[1] + h, max[2] + h],
        )
    }

    /// Отрезок шага в осях тела: у здания — мировые, у корпуса — локальные.
    fn local(&self, w: &World, p: V2) -> V2 {
        match self.target {
            Target::Building(_) => p,
            Target::Unit(id) => ship_local(&w.units[id.index as usize])(p),
        }
    }
}

/// Здание как тело: план — габарит футпринта по полуклеткам (как у
/// `_misc_IsBuildingInRay`, [`crate::ray`] п. 2), высота — короб `.prop`.
fn building_body(w: &World, j: usize) -> Body {
    let b = &w.buildings[j];
    let bc = &w.building_classes[b.class as usize];
    let (min, max) = footprint_aabb(bc, b.anchor);
    Body {
        target: Target::Building(BuildingId {
            index: j as u32,
            generation: b.generation,
        }),
        min,
        max,
        y: bc.aabb_y,
        owner: b.owner,
        ship: false,
        wall: bc.is_wall(),
    }
}

/// Корабль как тело: корпус `CustomAABB` в локальных осях
/// ([`ship_local`], [`crate::ray::hull_plan`]); у `fishboat` он вырожден и
/// никого не ловит (`objcustom.cfg:26606-26615`).
fn ship_body(w: &World, i: u32) -> Option<Body> {
    let u = &w.units[i as usize];
    if !u.is_playable() {
        return None;
    }
    let c = &w.classes[u.class as usize];
    let a = c.custom_aabb?;
    let (min, max) = crate::ray::hull_plan(a);
    if min.x == max.x || min.y == max.y {
        return None;
    }
    Some(Body {
        target: Target::Unit(UnitId {
            index: i,
            generation: u.generation,
        }),
        min,
        max,
        y: crate::ray::hull_height(a),
        owner: u.owner,
        ship: c.explmedia == EXPLMEDIA_SHIP,
        wall: false,
    })
}

/// БЛИЖАЙШЕЕ по ходу шага тело, чей короб задевает трёхмерный отрезок
/// `(a, ya) → (b, yb)`; `Fx` — параметр входа `t ∈ [0, 1]`.
///
/// Оригинал получает список столкнувшихся тел от движка
/// (`GetGameObjectMyCountCollidedObjects`, `nothing.inc:12`) и его порядок из
/// скриптов не выводится; мы берём ПЕРВОЕ ПО ХОДУ ПОЛЁТА — при шаге меньше
/// тайла два тела на одном шаге в поставке недостижимы, а порядок обязан
/// быть определён. Равные `t` разводятся по индексу: здания перед юнитами.
///
/// Перебираются все живые здания с дешёвым отсевом по габариту шага — тот же
/// выбор, что в [`crate::ray`] п. 3: геометрический тест точнее шага по
/// сетке, а ответ функции нужен один.
fn nearest_body(w: &World, a: V2, b: V2, ya: Fx, yb: Fx) -> Option<Body> {
    let h = projectile_half();
    let (lo, hi) = (
        V2::new(a.x.min(b.x) - h, a.y.min(b.y) - h),
        V2::new(a.x.max(b.x) + h, a.y.max(b.y) + h),
    );
    let mut best: Option<(Fx, Body)> = None;
    let mut consider = |body: Body, w: &World| {
        let (bmin, bmax) = body.inflated(w);
        let (la, lb) = (body.local(w, a), body.local(w, b));
        let Some(t) = crate::ray::segment_box_entry([la.x, la.y, ya], [lb.x, lb.y, yb], bmin, bmax)
        else {
            return;
        };
        if best.as_ref().is_none_or(|(bt, _)| t < *bt) {
            best = Some((t, body));
        }
    };
    let half = Fx::ONE / 2;
    for j in 0..w.buildings.len() {
        let b = &w.buildings[j];
        if !b.alive {
            continue;
        }
        // Дешёвый отсев ДО построения тела: габарит ВСЕЙ решётки маски
        // `w×h` вокруг якоря заведомо накрывает габарит занятых ячеек, а
        // считается восемью целыми действиями против прохода по ячейкам в
        // [`footprint_aabb`]. Смещение ячейки — `j − w/2` (`Footprint::
        // from_mask`), поэтому решётка занимает полуклетки
        // `[ax − w/2, ax + w − 1 − w/2]`.
        let fp = &w.building_classes[b.class as usize].footprint;
        let (ax, az) = b.anchor;
        let (fw, fh) = (i32::from(fp.w), i32::from(fp.h));
        let gmin = V2::new(
            Fx::from_num(ax - fw / 2) * half,
            Fx::from_num(az - fh / 2) * half,
        );
        let gmax = V2::new(
            Fx::from_num(ax + fw - fw / 2) * half,
            Fx::from_num(az + fh - fh / 2) * half,
        );
        if gmax.x < lo.x || gmin.x > hi.x || gmax.y < lo.y || gmin.y > hi.y {
            continue;
        }
        consider(building_body(w, j), w);
    }
    // Корабли: окно решётки юнитов вокруг шага. Корпус тянется до 3.2 тайла
    // от центра (`objcustom.cfg:26815-26822`), поэтому ±4 тайла хватает на
    // любой из девяти.
    let (x0, z0) = crate::map::Map::tile_of(lo);
    let (x1, z1) = crate::map::Map::tile_of(hi);
    for tz in z0 - 4..=z1 + 4 {
        for tx in x0 - 4..=x1 + 4 {
            for i in w.scratch.grid.iter_tile(&w.map, tx, tz) {
                if let Some(body) = ship_body(w, i) {
                    consider(body, w);
                }
            }
        }
    }
    best.map(|(_, body)| body)
}

/// `gObjProp[arg_proj.ownercid][arg_proj.ownerid].usage = gc_obj_usage_tower`
/// (`nothing.inc:28`) — класс стрелка по слоту, как у оригинала по
/// `ownercid/ownerid`: погибший стрелок класса не теряет.
fn shooter_is_tower(w: &World, owner: Option<Target>) -> bool {
    match owner {
        Some(Target::Building(id)) => w.buildings.get(id.index as usize).is_some_and(|b| {
            w.building_classes[b.class as usize].usage == crate::building::USAGE_TOWER
        }),
        Some(Target::Unit(id)) => w
            .units
            .get(id.index as usize)
            .is_some_and(|u| w.classes[u.class as usize].usage == crate::building::USAGE_TOWER),
        None => false,
    }
}

/// Шаг снаряда за тик из `(a, ya)` в `(b, yb)`: `a`/`b` — план
/// ([`crate::projectile::tick_segment`]), `ya`/`yb` — абсолютная высота
/// ([`crate::projectile::Projectile::height_at`]). См. док модуля.
pub(crate) fn step(w: &World, p: &Projectile, a: V2, b: V2, ya: Fx, yb: Fx) -> Step {
    let unchanged = Step {
        trg: p.target,
        snap: None,
    };
    let Some(wt) = w.weapons.get(p.weapon as usize) else {
        return unchanged;
    };
    if !wt.collision_detection() {
        return unchanged;
    }
    let Some(body) = nearest_body(w, a, b, ya, yb) else {
        return unchanged;
    };
    // `_weapon_OnCollide`: не со стрелком (`weapon.script:1248`).
    if p.owner == Some(body.target) {
        return unchanged;
    }
    // `:1250`, `:1256-1257` — тело становится целью.
    let qualifies = !body.ship && matches!(body.target, Target::Building(_))
        || body.ship && body.owner != p.owner_player;
    let mut trg = p.target;
    if p.target != Some(body.target) && (p.target.is_none() || !wt.use_owner_damage) && qualifies {
        trg = Some(body.target);
    }
    // `Nothing:23` — цель среди столкнувшихся, и это здание либо корабль.
    if trg != Some(body.target) || !(matches!(body.target, Target::Building(_)) || body.ship) {
        return Step { trg, snap: None };
    }
    // `Nothing:25-30` — башня не втыкает ядро в НЕ вражескую стену.
    if body.wall && !w.is_enemy(body.owner, p.owner_player) && shooter_is_tower(w, p.owner) {
        return Step { trg, snap: None };
    }
    // `Nothing:43-63` — луч по НЕраздутому коробу тела (`:56`), из точки на
    // единичный вектор позади позиции; `dst < 2` от неё до точки пересечения.
    // Столкновение (`t`) и пересечение — разные короба и разные события:
    // движку хватает касания габаритов, чтобы назначить цель, а втыкание идёт
    // отдельным лучом и может случиться тактом позже.
    let (bmin, bmax) = body.boxed(w);
    let (la, lb) = (body.local(w, a), body.local(w, b));
    let Some(t) = crate::ray::segment_box_entry([la.x, la.y, ya], [lb.x, lb.y, yb], bmin, bmax)
    else {
        return Step { trg, snap: None };
    };
    // Длина шага — ТРЁХМЕРНАЯ (`:43-46` нормируют вектор вместе с
    // вертикальной скоростью).
    let d = b - a;
    let dst = Fx::ONE + t * V2::new(d.len(), yb - ya).len();
    if dst >= hit_threshold() {
        return Step { trg, snap: None };
    }
    Step { trg, snap: Some(t) }
}

/// «Есть хоть одно столкнувшееся тело» —
/// `GetGameObjectCountCollidedObjectsByHandle(myHnd) > 0` (`doexplode.inc:35`)
/// для лежащего на земле снаряда. Три вида тел, все — на высоте `0`:
///
/// * здание или корпус, чей короб (с запасом на AABB снаряда) накрывает точку
///   ([`nearest_body`] с вырожденным шагом);
/// * юнит: AABB `±0.25` по X/Z (`refunit.prop:83-92`, `Detection = True`,
///   `:77`) против AABB снаряда — то есть ближе полутайла по обеим осям;
/// * объект среды: дерево, камень, залежь — AABB `±0.5` по X/Z
///   (`refenv.prop:83-92`, `Detection = True`, `:77`).
///
/// Объекты среды входят в счёт наравне со зданиями: у них та же секция
/// `collisionmeshproperty` с `Detection = True`, а `bexists` (`:35`) считает
/// ВСЕ столкнувшиеся тела без разбора вида. Дерево в 0.75 тайла от точки
/// падения держит ядру потерянную цель.
///
/// Долг: короб среды берётся общий, из шаблона `refenv.prop`. Двадцать три
/// `.prop` в `data/objects/env` его переопределяют (`stones3.prop:9-18` —
/// `±0.6` по X/Z), но породы объекта ([`crate::economy::ResourceNode::art`])
/// в короб пока не разворачиваются: таблица габаритов по 187 породам — это
/// отдельный извлекатель.
pub(crate) fn any_body_at(w: &World, at: V2) -> bool {
    let ground = w.map.surface_height_at(at);
    if nearest_body(w, at, at, ground, ground).is_some() {
        return true;
    }
    let reach = projectile_half() * 2;
    let (cx, cy) = crate::map::Map::tile_of(at);
    for ty in cy - 1..=cy + 1 {
        for tx in cx - 1..=cx + 1 {
            for i in w.scratch.grid.iter_tile(&w.map, tx, ty) {
                let u = &w.units[i as usize];
                if !u.is_playable() {
                    continue;
                }
                if (u.pos.x - at.x).abs() < reach && (u.pos.y - at.y).abs() < reach {
                    return true;
                }
            }
        }
    }
    env_body_at(w, at)
}

/// Полуразмер AABB объекта среды по X/Z — `0.5` (`refenv.prop:84`, `:89`).
fn env_half() -> Fx {
    Fx::ONE / 2
}

/// Объект среды, чей AABB (с запасом на AABB снаряда) накрывает точку.
/// Поле пшеницы не в счёт: у него нет объекта с коллизией — это раскраска
/// земли ([`crate::field`]).
fn env_body_at(w: &World, at: V2) -> bool {
    let reach = env_half() + projectile_half();
    let mut hit = false;
    w.for_each_node_near(at, reach + Fx::ONE, |i| {
        if hit {
            return;
        }
        let n = &w.nodes[i as usize];
        if !n.alive || n.field.is_some() {
            return;
        }
        if (n.pos.x - at.x).abs() <= reach && (n.pos.y - at.y).abs() <= reach {
            hit = true;
        }
    });
    hit
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::building::{BuildingClass, Footprint};
    use crate::map::Map;
    use crate::scenario;
    use crate::weapon::{Life, Propagation, WeaponType};

    fn fx(v: i64) -> Fx {
        Fx::from_num(v)
    }

    /// Решётка юнитов собирается в начале тика; тесты зовут `step`/`any_body_at`
    /// напрямую, поэтому пересобирают её руками.
    fn regrid(w: &mut World) {
        let mut g = std::mem::take(&mut w.scratch.grid);
        g.rebuild(&w.map, &w.units);
        w.scratch.grid = g;
    }

    /// Летящий тип с коллизией: ядро (`angle`, бесконечная жизнь).
    fn cannonball(sid: &str, use_owner_damage: bool) -> WeaponType {
        WeaponType {
            sid: sid.into(),
            damage: 100,
            radius: Fx::ZERO,
            gravity: fx(15) / 4,
            propagation: Propagation::Angle,
            phys: fx(10),
            life: Life::Infinite,
            use_owner_damage,
            check_friend_on_line: true,
            sync: Vec::new(),
            child_min: 0,
            child_max: 0,
            childs: Vec::new(),
            custom: Vec::new(),
        }
    }

    /// Мир: класс 0 — казарма 4×4 полуклетки, класс 1 — стена 2×2.
    fn world() -> World {
        let mut w = World::new(2, Map::open(64, 64), scenario::m1_classes());
        let mut wall = BuildingClass::simple("wall", 1000, Footprint::rect(2, 2));
        wall.bwall = true;
        let mut tower = BuildingClass::simple("tower", 1000, Footprint::rect(2, 2));
        tower.usage = crate::building::USAGE_TOWER;
        w.building_classes = vec![
            BuildingClass::simple("bar", 1000, Footprint::rect(4, 4)),
            wall,
            tower,
        ];
        w.weapons = vec![
            cannonball("", false),
            cannonball("BALL", false),
            cannonball("GRE", true),
        ];
        w
    }

    fn proj(weapon: u16, owner: Target, owner_player: u8, start: V2, dest: V2) -> Projectile {
        Projectile {
            generation: 0,
            alive: true,
            weapon,
            owner: Some(owner),
            owner_player,
            owner_damage: 0,
            kind: 0,
            target: None,
            start,
            dest,
            start_y: Fx::ZERO,
            dest_y: Fx::ZERO,
            fuse: 0,
        }
    }

    /// Ядро, летящее в футпринт здания, втыкается в его кромку: цель —
    /// здание, точка — вход отрезка шага; шаг, не дошедший до кромки, ничего
    /// не меняет; ядро, чья точка взрыва вне футпринта, здание не ловит.
    #[test]
    fn ball_sticks_into_the_building_it_lands_in() {
        let mut w = world();
        let b = w.place_building(1, 0, V2::new(fx(20), fx(20))).unwrap();
        let (min, max) =
            footprint_aabb(&w.building_classes[0], w.buildings[b.index as usize].anchor);
        let shooter = w.spawn(0, scenario::CLASS_PIKEMAN, V2::new(fx(5), fx(20)));
        let p = proj(
            1,
            Target::Unit(shooter),
            0,
            V2::new(fx(5), fx(20)),
            V2::new(fx(20), fx(20)),
        );
        // Шаг далеко от кромки.
        let s = step(
            &w,
            &p,
            V2::new(fx(10), fx(20)),
            V2::new(fx(11), fx(20)),
            Fx::ZERO,
            Fx::ZERO,
        );
        assert_eq!(
            s,
            Step {
                trg: None,
                snap: None
            }
        );
        // Шаг через кромку: вход ровно на min.x.
        let a = V2::new(min.x - Fx::ONE / 2, fx(20));
        let bpt = V2::new(min.x + Fx::ONE / 2, fx(20));
        let s = step(&w, &p, a, bpt, Fx::ZERO, Fx::ZERO);
        assert_eq!(s.trg, Some(Target::Building(b)));
        assert_eq!(s.snap, Some(Fx::ONE / 2));
        // Точка прицеливания ЗА зданием ничего не меняет: тело стои́т
        // поперёк траектории, и пологий выстрел втыкается в него (кирпич
        // N-K142; до него «пробой» смотрел только под точку взрыва).
        let far = V2::new(max.x + fx(3), fx(20));
        let p2 = Projectile {
            dest: far,
            ..p.clone()
        };
        let s = step(&w, &p2, a, bpt, Fx::ZERO, Fx::ZERO);
        assert_eq!(s.trg, Some(Target::Building(b)));
        assert_eq!(s.snap, Some(Fx::ONE / 2));
        // Стрела — без коллизии (`weapon.script:456-463`): `STRELA` по sid.
        w.weapons[1].sid = "STRELA".into();
        let s = step(&w, &p, a, bpt, Fx::ZERO, Fx::ZERO);
        assert_eq!(
            s,
            Step {
                trg: None,
                snap: None
            }
        );
    }

    /// `nothing.inc:25-30`: башня не втыкает ядро в свою (и союзную) стену —
    /// цель при этом стеной СТАНОВИТСЯ (`weapon.script:1257`), а вот пушка в
    /// ту же стену втыкается.
    #[test]
    fn tower_does_not_stick_into_its_own_wall() {
        let mut w = world();
        let wall = w.place_building(0, 1, V2::new(fx(20), fx(20))).unwrap();
        let tower = w.place_building(0, 2, V2::new(fx(8), fx(20))).unwrap();
        let (min, _) = footprint_aabb(
            &w.building_classes[1],
            w.buildings[wall.index as usize].anchor,
        );
        let a = V2::new(min.x - Fx::ONE / 2, fx(20));
        let bpt = V2::new(min.x + Fx::ONE / 2, fx(20));
        let p = proj(
            1,
            Target::Building(tower),
            0,
            V2::new(fx(8), fx(20)),
            V2::new(fx(20), fx(20)),
        );
        let s = step(&w, &p, a, bpt, Fx::ZERO, Fx::ZERO);
        assert_eq!(
            s,
            Step {
                trg: Some(Target::Building(wall)),
                snap: None
            }
        );
        // Вражеская стена — втыкается.
        w.buildings[wall.index as usize].owner = 1;
        let s = step(&w, &p, a, bpt, Fx::ZERO, Fx::ZERO);
        assert_eq!(s.snap, Some(Fx::ONE / 2));
        // Пушка (юнит) в свою стену — втыкается.
        w.buildings[wall.index as usize].owner = 0;
        let gun = w.spawn(0, scenario::CLASS_PIKEMAN, V2::new(fx(5), fx(20)));
        let p = proj(
            1,
            Target::Unit(gun),
            0,
            V2::new(fx(5), fx(20)),
            V2::new(fx(20), fx(20)),
        );
        let s = step(&w, &p, a, bpt, Fx::ZERO, Fx::ZERO);
        assert_eq!(s.snap, Some(Fx::ONE / 2));
    }

    /// `weapon.script:1250`: у оружия с `buseownerdamage` уже назначенная цель
    /// не подменяется телом, а `Nothing:23` без цели среди столкнувшихся не
    /// втыкает; та же граната в СВОЮ цель — втыкается.
    #[test]
    fn owner_damage_weapon_keeps_its_target() {
        let mut w = world();
        let a_b = w.place_building(1, 0, V2::new(fx(20), fx(20))).unwrap();
        let other = w.place_building(1, 0, V2::new(fx(40), fx(20))).unwrap();
        let (min, _) = footprint_aabb(
            &w.building_classes[0],
            w.buildings[a_b.index as usize].anchor,
        );
        let gren = w.spawn(0, scenario::CLASS_PIKEMAN, V2::new(fx(5), fx(20)));
        let mut p = proj(
            2,
            Target::Unit(gren),
            0,
            V2::new(fx(5), fx(20)),
            V2::new(fx(20), fx(20)),
        );
        p.target = Some(Target::Building(other));
        let a = V2::new(min.x - Fx::ONE / 2, fx(20));
        let bpt = V2::new(min.x + Fx::ONE / 2, fx(20));
        let s = step(&w, &p, a, bpt, Fx::ZERO, Fx::ZERO);
        assert_eq!(
            s,
            Step {
                trg: Some(Target::Building(other)),
                snap: None
            }
        );
        p.target = Some(Target::Building(a_b));
        let s = step(&w, &p, a, bpt, Fx::ZERO, Fx::ZERO);
        assert_eq!(s.snap, Some(Fx::ONE / 2));
    }

    /// `nothing.inc:63`: вход дальше двух единиц от точки старта луча (тайл
    /// позади) в этом такте не останавливает — цель уже назначена, снаряд
    /// летит дальше.
    #[test]
    fn far_intersection_waits_for_the_next_tick() {
        let mut w = world();
        let b = w.place_building(1, 0, V2::new(fx(20), fx(20))).unwrap();
        let (min, _) = footprint_aabb(&w.building_classes[0], w.buildings[b.index as usize].anchor);
        let gun = w.spawn(0, scenario::CLASS_PIKEMAN, V2::new(fx(5), fx(20)));
        let p = proj(
            1,
            Target::Unit(gun),
            0,
            V2::new(fx(5), fx(20)),
            V2::new(fx(20), fx(20)),
        );
        // Шаг 3 тайла, кромка на 1.5 от начала: dst = 2.5.
        let a = V2::new(min.x - fx(3) / 2, fx(20));
        let bpt = V2::new(min.x + fx(3) / 2, fx(20));
        let s = step(&w, &p, a, bpt, Fx::ZERO, Fx::ZERO);
        assert_eq!(
            s,
            Step {
                trg: Some(Target::Building(b)),
                snap: None
            }
        );
    }

    /// Столкнувшиеся тела для `bexists` (`doexplode.inc:35`): пусто в чистом
    /// поле, юнит в полутайле — есть, здание под точкой — есть.
    #[test]
    fn bodies_at_point() {
        let mut w = world();
        let at = V2::new(fx(30), fx(30));
        regrid(&mut w);
        assert!(!any_body_at(&w, at));
        let u = w.spawn(
            0,
            scenario::CLASS_PIKEMAN,
            V2::new(fx(30) + Fx::ONE / 4, fx(30)),
        );
        regrid(&mut w);
        assert!(any_body_at(&w, at));
        w.units[u.index as usize].pos = V2::new(fx(31), fx(30));
        regrid(&mut w);
        assert!(!any_body_at(&w, at));
        let far = V2::new(fx(44), fx(44));
        assert!(!any_body_at(&w, far));
        w.place_building(1, 0, far).unwrap();
        assert!(any_body_at(&w, far));
    }

    /// Объект среды входит в счёт столкнувшихся тел наравне со зданием
    /// (`doexplode.inc:35` считает ВСЕ тела, а у дерева та же секция
    /// `collisionmeshproperty` с `Detection = True`, `refenv.prop:77`).
    /// Короб `±0.5` по X/Z (`:84`, `:89`) плюс полуразмер снаряда `±0.25`
    /// (`initial.inc:12-13`) — дерево в 0.75 тайла считается, в 0.8 уже нет.
    #[test]
    fn a_tree_counts_as_a_collided_body() {
        let mut w = world();
        let at = V2::new(fx(30), fx(30));
        regrid(&mut w);
        assert!(!any_body_at(&w, at));
        let tree = w.spawn_resource_node(
            crate::economy::RES_WOOD,
            V2::new(fx(30) + Fx::from_num(3) / 4, fx(30)),
            100,
        );
        assert!(any_body_at(&w, at), "дерево в 0.75 тайла");
        w.nodes[tree.index as usize].pos = V2::new(fx(30) + Fx::from_num(4) / 5, fx(30));
        w.touch_nodes();
        w.rebuild_node_grid();
        assert!(!any_body_at(&w, at), "дерево в 0.8 тайла");
        // Поле пшеницы — раскраска земли, объекта с коллизией у него нет.
        w.nodes[tree.index as usize].pos = V2::new(fx(30), fx(30));
        w.nodes[tree.index as usize].field = Some(crate::field::Field::default());
        w.touch_nodes();
        w.rebuild_node_grid();
        assert!(!any_body_at(&w, at), "поле не тело");
    }
}
