//! Гейты стрельбы: «здание на линии», «свои под ядром», «свои под картечью»
//! (кирпич N-R1-f, спека `docs/spec/friendly-fire-gates.md`).
//!
//! Три проверки, из-за которых оригинал ОТКАЗЫВАЕТСЯ стрелять, хотя цель в
//! радиусе и перезарядка кончилась:
//!
//! | гейт | процедура | где стои́т |
//! |---|---|---|
//! | [`crate::ray::building_in_ray`] | `_misc_IsBuildingInRay` (`misc.script:2241-2380`) | `_unit_TryAttack` (`unit.script:8264`), `_unit_TryAttackPoint` (`:7687`), `_unit_BuildingTryAttack` (`:8528`) |
//! | [`explosion_ok`] | `_unit_CheckFriendlyFireExplosion` (`unit.script:5290-5332`) | те же места, но `kind = cannonball` и только АВТО-цель (`:8270`, `:8533`) |
//! | [`cannister_ok`] | `_unit_CheckFriendlyFireCannister` (`unit.script:5336-5441`) | `_unit_TryAttack`, `kind = cannister`, только авто-цель (`:8269`) |
//!
//! # Три вещи, на которых легко ошибиться
//!
//! 1. **Гейт висит на ОРУЖИИ, а не на юните.** Луч проверяет только тип
//!    снаряда с `bcheckfriendonline` (`weapon.script:56`, выключен у десяти
//!    типов — `:483-492`), поэтому мушкетёр, лучник, гренадёр, гаубица,
//!    картечь и мортира стреляют сквозь свой дом, а ядро пушки, органки,
//!    башни и корабля — нет.
//! 2. **Expl/Cann не действуют на приказ игрока.** Оба стоят под
//!    `not bLockTarget` (`unit.script:8269-8270`), а приказ игрока всегда
//!    ставит `locktarget` (`player.script:1415`, `:1417`). Луч — действует и
//!    на приказ.
//! 3. **Отказ не тратит ничего**: ни ресурсов, ни перезарядки — только
//!    `attackdelay := max(…, 1 c)` и сброс авто-цели (`:8271-8302`).
//!    `_unit_ApplyWeaponCost` в ветке отказа не вызывается, поэтому у нас
//!    гейты стоят ДО списания.
//!
//! # Луч здесь не живёт
//!
//! `_misc_IsBuildingInRay` уже перенесён кирпичом N-R1-a — [`crate::ray`],
//! общий с обстрелом точки и башнями. Второй копии луча в ядре нет; этот
//! модуль его только ЗОВЁТ, добавляя гейт `bcheckfriendonline`
//! ([`checks_line`]).
//!
//! # Мортиры здесь нет
//!
//! У мортиры (`DIMMORT2NEW`, `unit.script:1771-1789`) гейтов нет вовсе: kind
//! `mortarball` (не `cannonball`), флаг луча снят (`weapon.script:490`).
//! Единственная её защита от самострела — supermortar-поиск, целящийся только
//! в ячейки со зданиями (`unit.script:11313`); он живёт в выборе цели, не
//! здесь.

use crate::fx::{Fx, V2};
use crate::grid::{ScanGrid, SCAN_CELL};
use crate::world::World;

/// Кто стреляет — то, что обе FF-проверки читают у `goHnd`. Юнит и здание
/// приходят сюда одинаково: `_unit_CheckFriendlyFire*` работает с `TObj`,
/// который у оригинала общий (башня — такой же объект, `unit.script:8533`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Shooter {
    /// `TObj.pl` — от него берётся `enemyplmask` (`unit.script:5298`).
    pub owner: u8,
    /// `GetGameObjectPosition{X,Z}ByHandle` (`:5302-5303`).
    pub pos: V2,
    /// `objbase[cid][id].weapon[0].dispertion` — **всегда слот 0**, даже когда
    /// стреляет второй ствол (`unit.script:5300`). Хранится в тайлах, как у
    /// оригинала.
    pub disp0: Fx,
    /// `_unit_GetUsage(goHnd)` (`:5306`) — нужен ровно одному сравнению
    /// [`USAGE_MORTAR`] и выбору ветви картечи [`USAGE_MCANNON`].
    pub usage: i64,
}

/// `gc_obj_usage_mortar = 9` (`dmscript.global:316`). Это ГАУБИЦА
/// (`unit.script:1758`), а не мортира: у той `usage = supermortar = 18`
/// (`:1789`), и в радиус 3.75 она не попадает.
pub(crate) const USAGE_MORTAR: i64 = 9;
/// `gc_obj_usage_mcannon = 31` (`dmscript.global:338`) — многоствольная пушка
/// (`unit.script:1816`). Отличается от пушки ТОЛЬКО весами кругов картечи.
pub(crate) const USAGE_MCANNON: i64 = 31;

/// `dmgRad` ядра, тайлы (`unit.script:5310`).
fn dmg_radius_default() -> Fx {
    Fx::from_num(5) / 4
}

/// `dmgRad` гаубицы, тайлы (`unit.script:5308`).
fn dmg_radius_mortar() -> Fx {
    Fx::from_num(15) / 4
}

/// «Свои под ядром» — `_unit_CheckFriendlyFireExplosion`
/// (`unit.script:5290-5332`). `true` = стрелять можно.
///
/// ```text
/// disp    := objbase.weapon[0].dispertion                         // :5300
/// dist    := VectorDistance(px, pz, tx, tz)                       // :5304
/// maxdisp := dist*disp*gc_pixels_to_tile/2000                     // :5305
/// dmgRad  := 3.75 если usage = mortar, иначе 1.25                 // :5307-5310
/// список  := MakeListObjectsInRadius(tx, tz, maxdisp+dmgRad, True,
///                                    1 shl body, 0, False)        // :5313
/// Result  := enemycount >= friendcount*4                          // :5329
/// ```
///
/// Побочный эффект оригинала `SetRandomKey(floor(random*gc_MaxInt))`
/// (`:5301`, комментарий «needed to sync multiplayer arg.frnd») НЕ
/// воспроизводится: у нас гейт обязан быть чистой функцией от [`World`], а
/// пере-сеивание общего RNG сдвинуло бы всю партию. Спека §7 п. 3 помечает
/// это как решение владельца, если когда-нибудь понадобится бит-в-бит.
pub(crate) fn explosion_ok(w: &World, sg: &ScanGrid, s: Shooter, point: V2) -> bool {
    let dist = (point - s.pos).len();
    // disp хранится в тайлах, формула домножает его на gc_pixels_to_tile
    // (160/3) — то же выражение, что в `projectile::apply_dispersion`.
    let maxdisp = dist * s.disp0 * 160 / 3 / 2000;
    let dmg_rad = if s.usage == USAGE_MORTAR {
        dmg_radius_mortar()
    } else {
        dmg_radius_default()
    };
    let (enemy, friend) = count_bodies(w, sg, s.owner, point, maxdisp + dmg_rad);
    // Пусто вокруг (0:0) → 0 >= 0 → стрелять можно (`:5329`).
    enemy >= friend * 4
}

/// Центры кругов картечи вдоль ствола, тайлы (`unit.script:5376-5381`,
/// `:5395-5400` — обе ветви `case` идентичны): 0.75, 1.5, 3, 4.875, 6.75,
/// 8.625.
const CANNISTER_DST: [(i32, i32); 6] = [(3, 4), (3, 2), (3, 1), (39, 8), (27, 4), (69, 8)];
/// Радиусы тех же кругов, сотые доли тайла (`:5368-5373`, `:5387-5392`):
/// 0.47, 0.94, 1.41, 2.35, 2.82, 3.29.
const CANNISTER_RAD: [i32; 6] = [47, 94, 141, 235, 282, 329];
/// Веса кругов у пушки: `i<5 → 4, иначе 2` (`unit.script:5411-5415`).
const CANNISTER_WEIGHT_CANNON: [u32; 6] = [4, 4, 4, 4, 4, 2];
/// Веса кругов у многоствольной: `i>2 → 1, иначе 5-i` (`:5404-5409`).
const CANNISTER_WEIGHT_MCANNON: [u32; 6] = [5, 4, 3, 1, 1, 1];

/// «Свои под картечью» — `_unit_CheckFriendlyFireCannister`
/// (`unit.script:5336-5441`). `true` = стрелять можно.
///
/// Конус картечи в оригинале — не фигура, а ШЕСТЬ КРУГОВ-СЭМПЛОВ на оси
/// выстрела: центр i-го = `юнит + VectorRotateY((dst_i,0,0), angle)`
/// (`:5416-5420`), то есть `pos + dst_i·направление`
/// (`_misc_GetDirAngleToXVector` и `VectorRotateY` взаимно обратны,
/// `misc.script:1475-1487`, `unit.script:10993-10995`). Каждый найденный в
/// круге добавляет ВЕС круга, поэтому один юнит, попавший в два круга,
/// считается дважды (`fChecked` тут не используется).
///
/// `check_in_front` — аргумент `bCheckInFront`, в `_unit_TryAttack` он равен
/// `not bTurn` (`:8269`): пока орудие доворачивается, конус считается К ЦЕЛИ,
/// а когда уже смотрит — ПО СТВОЛУ.
pub(crate) fn cannister_ok(
    w: &World,
    sg: &ScanGrid,
    s: Shooter,
    facing: V2,
    point: V2,
    check_in_front: bool,
) -> bool {
    let dir = if check_in_front {
        // `GetGameObjectTransformedVirtualDirection*` (`:5348-5351`) — куда
        // смотрит корпус.
        facing.norm()
    } else {
        (point - s.pos).norm()
    };
    // `_misc_GetDirAngleToXVector` от нулевого вектора даёт 0
    // (`misc.script:1484-1486`), то есть направление +X.
    let dir = if dir == V2::ZERO {
        V2::new(Fx::ONE, Fx::ZERO)
    } else {
        dir
    };
    let weights = if s.usage == USAGE_MCANNON {
        &CANNISTER_WEIGHT_MCANNON
    } else {
        &CANNISTER_WEIGHT_CANNON
    };
    let (mut enemy, mut friend) = (0u32, 0u32);
    for i in 0..6 {
        let (n, d) = CANNISTER_DST[i];
        let dst = Fx::from_num(n) / Fx::from_num(d);
        let rad = Fx::from_num(CANNISTER_RAD[i]) / Fx::from_num(100);
        let center = s.pos + dir.scale(dst);
        let (e, f) = count_bodies(w, sg, s.owner, center, rad);
        enemy += e * weights[i];
        friend += f * weights[i];
    }
    enemy >= friend * 4
}

/// `_misc_MakeListObjectsInRadius(x, z, r, bcheckdist = True,
/// mmask = 1 shl body, needcount = 0, bAddRadius = False)`
/// (`misc.script:2637-2680`) плюс разбор списка на своих и врагов
/// (`unit.script:5316-5327`, `:5427-5436`). Возвращает `(врагов, своих)`.
///
/// **Квирк одной ячейки перенесён буквально**: радиус в ячейках —
/// `floor(r/gc_scangrid_size)` БЕЗ `+1` (`misc.script:2649-2650` при
/// `bAddRadius = False`), поэтому при `r < 4` тайлов проверка видит ровно
/// ОДНУ ячейку 4×4 — ту, где лежит центр. Юнит в соседней ячейке, но внутри
/// круга, для гейта не существует. У пушки (disp 225 px, dmgRad 1.25) это
/// почти всегда так; у гаубицы (dmgRad 3.75) окно вырастает до 3×3.
///
/// Кандидаты — только объекты материала `body` (`gc_obj_material_body = 1`):
/// артиллерия (`iron`), корабли (`wood`) и здания в счёт не идут. Мёртвых и
/// спрятанных в скан-сетке нет (`unit.script:3974`, `GetGameObjectVisible` в
/// `misc.script:2662`) — это уже обеспечено [`ScanGrid::rebuild`].
fn count_bodies(w: &World, sg: &ScanGrid, owner: u8, center: V2, r: Fx) -> (u32, u32) {
    let (cx, cy) = ScanGrid::cell_of(center);
    // `_misc_PosToScanGridIndices` вернул False — список пуст, процедура не
    // делает ничего (`misc.script:2641`).
    if !sg.has_cell(cx, cy) {
        return (0, 0);
    }
    let (l, t, right, bottom) = sg.window(cx, cy, cell_radius(r));
    let r2 = r * r;
    let (mut enemy, mut friend) = (0u32, 0u32);
    for x in l..=right {
        for y in t..=bottom {
            for entry in sg.cell(x, y) {
                let Some(j) = ScanGrid::unit_of(*entry) else {
                    continue;
                };
                let u = &w.units[j];
                if w.classes[u.class as usize].material != crate::class::MATERIAL_BODY {
                    continue;
                }
                if (u.pos - center).len_sq() > r2 {
                    continue;
                }
                // `benemy := (enemyplmask and gPlayer[pl].myplmask) <> 0`
                // (`:5322-5323`): союзники и нейтралы — «свои».
                if w.is_enemy(owner, u.owner) {
                    enemy += 1;
                } else {
                    friend += 1;
                }
            }
        }
    }
    (enemy, friend)
}

/// `rx1 := floor(r/gc_scangrid_size)` без `+1` (`misc.script:2649-2650`).
fn cell_radius(r: Fx) -> i32 {
    if r <= Fx::ZERO {
        return 0;
    }
    (r / Fx::from_num(SCAN_CELL)).floor().to_num::<i32>()
}

/// Проверяет ли ЭТОТ ствол линию огня: `weapon[i].weaponid = 0` или у типа
/// снаряда снят `bcheckfriendonline` — луча нет (`unit.script:8264`, `:7687`,
/// `:8528`).
///
/// Флаг висит на ТИПЕ СНАРЯДА, а не на носителе (`weapon.script:56`,
/// выключатель `:483-492`), поэтому у пушки ядро (`PPOINTT`) луч проверяет, а
/// её же картечь (`PSMPOINTTPUS`) — нет.
pub(crate) fn checks_line(w: &World, wp: &crate::class::WeaponClass) -> bool {
    wp.weapon_type != crate::weapon::WEAPON_NONE
        && w.weapons
            .get(wp.weapon_type as usize)
            .is_some_and(|t| t.check_friend_on_line)
}

/// Нужна ли этому выстрелу СКАН-СЕТКА — то есть будет ли считаться «свои
/// вокруг». Только `cannonball`/`cannister` и только у авто-цели
/// (`unit.script:8269-8270`): у приказа игрока (`bLockTarget`) обе проверки
/// пропускаются, и сетку строить незачем.
pub(crate) fn needs_bodies(wp: &crate::class::WeaponClass, lock: bool) -> bool {
    !lock
        && matches!(
            wp.kind,
            crate::class::KIND_CANNONBALL | crate::class::KIND_CANNISTER
        )
}

/// Все три гейта выстрела ЮНИТА разом — `unit.script:8262-8270`:
///
/// ```text
/// FriendOnLine := 0, если weaponid=0 или не bcheckfriendonline,
///                 иначе _misc_IsBuildingInRay(goHnd, px, py+0.5, pz,
///                                             tx, ty+0.5, tz)      // :8263-8267
/// отказ, если FriendOnLine<>0
///        или (kind=cannister  и not bLockTarget и not CheckFFCannister)  // :8269
///        или (kind=cannonball и not bLockTarget и not CheckFFExplosion)  // :8270
/// ```
///
/// `turning` — `bTurn` вызывающего: он идёт в `bCheckInFront = not bTurn`
/// картечи (`:8269`).
///
/// **Подъём концов луча на `+0.5` по Y (`:8267`) не переносится**: наш
/// [`crate::ray::building_in_ray`] двумерный (высот у зданий в ядре нет), и
/// обе поправки по Y — и `+0.5`, и зажим `0.05` (`misc.script:2285-2293`) —
/// влияют только на нативный рейкаст по объёмному AABB.
pub(crate) fn unit_shot_allowed(
    w: &World,
    sg: &ScanGrid,
    i: usize,
    wp: &crate::class::WeaponClass,
    target_pos: V2,
    turning: bool,
) -> bool {
    let u = &w.units[i];
    // `bLockTarget := orders[curOrder].info.progress = locktarget`
    // (`unit.script:7837`). Приказ игрока «атаковать вот этого» всегда
    // locktarget (`player.script:1415`, `:1417`), автопоиск — никогда.
    let lock = matches!(u.order, crate::world::Order::Attack { lock: true, .. });
    // `ignoreHnd = goHnd` (`:8265`) снимает с линии самого стрелка: с
    // кирпича N-K81b луч держат и союзные КОРАБЛИ (`CustomAABB`,
    // misc.script:2343-2346), и стреляющий корабль обязан не видеть себя.
    if checks_line(w, wp)
        && crate::ray::obstacle_in_ray(w, u.owner, None, Some(i as u32), u.pos, target_pos)
            .is_some()
    {
        return false;
    }
    if lock {
        return true;
    }
    let class = &w.classes[u.class as usize];
    let s = Shooter {
        owner: u.owner,
        pos: u.pos,
        // `objbase.weapon[0].dispertion` — ВСЕГДА нулевой слот (`:5300`),
        // даже когда стреляет картечь из первого.
        disp0: class.slot(0).map_or(Fx::ZERO, |w0| w0.dispersion),
        usage: class.usage,
    };
    match wp.kind {
        crate::class::KIND_CANNISTER => cannister_ok(w, sg, s, u.facing, target_pos, !turning),
        crate::class::KIND_CANNONBALL => explosion_ok(w, sg, s, target_pos),
        _ => true,
    }
}

/// «Свои под ядром» для ЗДАНИЯ — `_unit_BuildingTryAttack` (`unit.script:8533`).
///
/// Луча здесь нет намеренно: у башни он стои́т строкой выше (`:8531`) и уже
/// перенесён в [`crate::building_combat`] кирпичом N-R1-a — со своим
/// `ignoreHnd = goHnd`, без которого башня закрывала бы себе линию
/// собственным футпринтом. Дублировать вызов ради «одной функции на все
/// гейты» значило бы гонять перебор зданий дважды за выстрел.
///
/// Условие оригинала — `orders[0].itype <> attackpoint` И
/// `orders[0].info.progress <> locktarget` (`:8533`). Первое неравенство у
/// нас ЖИВОЕ: приказ обстрела точки у зданий есть (кирпич N-K84,
/// `Building::attack_point`), и по нему гейт пропускается — это проверяет
/// вызывающий. Второе всегда истинно: очереди приказов с `locktarget` у
/// зданий нет. Картечи у зданий не бывает.
pub(crate) fn building_shot_allowed(
    w: &World,
    sg: &ScanGrid,
    b: usize,
    wp: &crate::class::WeaponClass,
    target_pos: V2,
) -> bool {
    if wp.kind != crate::class::KIND_CANNONBALL {
        return true;
    }
    let bl = &w.buildings[b];
    let class = &w.building_classes[bl.class as usize];
    let s = Shooter {
        owner: bl.owner,
        pos: bl.pos(),
        disp0: class.weapon.as_ref().map_or(Fx::ZERO, |w0| w0.dispersion),
        usage: class.usage,
    };
    explosion_ok(w, sg, s, target_pos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Map;

    fn v(x: i64, y: i64) -> V2 {
        V2::new(Fx::from_num(x), Fx::from_num(y))
    }

    /// Мир из m1-набора: тела для подсчёта — пикинёры (материал `body`).
    /// Двое игроков, команды по умолчанию — «каждый сам за себя», то есть
    /// 0 и 1 враги (`World::new`).
    fn world() -> World {
        World::new(1, Map::open(64, 64), crate::scenario::m1_classes())
    }

    /// Пикинёр `owner` в точке — класс 0 m1-набора (`scenario::m1_classes`).
    fn body(w: &mut World, owner: u8, x: i64, y: i64) {
        let pos = V2::new(Fx::from_num(x), Fx::from_num(y));
        w.spawn(owner, 0, pos);
    }

    fn grid(w: &World) -> ScanGrid {
        let mut sg = ScanGrid::default();
        sg.rebuild(&w.map, &w.units, &w.buildings);
        sg
    }

    /// Стрелок без разброса: `maxdisp = 0`, значит радиус проверки — ровно
    /// `dmgRad` (1.25 или 3.75).
    fn shooter(owner: u8, x: i64, y: i64, usage: i64) -> Shooter {
        Shooter {
            owner,
            pos: v(x, y),
            disp0: Fx::ZERO,
            usage,
        }
    }

    /// Таблицы картечи — числа `unit.script:5368-5381` (и идентичная им ветвь
    /// многостволки `:5387-5400`) плюс веса `:5404-5415`.
    #[test]
    fn cannister_tables_are_from_the_script() {
        let q = |n: i64, d: i64| Fx::from_num(n) / Fx::from_num(d);
        let dst: Vec<Fx> = CANNISTER_DST
            .iter()
            .map(|(n, d)| Fx::from_num(*n) / Fx::from_num(*d))
            .collect();
        assert_eq!(
            dst,
            vec![q(3, 4), q(3, 2), q(3, 1), q(39, 8), q(27, 4), q(69, 8)],
            "0.75 / 1.5 / 3 / 4.875 / 6.75 / 8.625 тайла"
        );
        let rad: Vec<Fx> = CANNISTER_RAD
            .iter()
            .map(|r| Fx::from_num(*r) / Fx::from_num(100))
            .collect();
        assert_eq!(
            rad,
            vec![
                q(47, 100),
                q(94, 100),
                q(141, 100),
                q(235, 100),
                q(282, 100),
                q(329, 100)
            ],
            "0.47 / 0.94 / 1.41 / 2.35 / 2.82 / 3.29 тайла"
        );
        // `if (i<5) then weight := 4 else weight := 2` (:5411-5415).
        assert_eq!(CANNISTER_WEIGHT_CANNON, [4, 4, 4, 4, 4, 2]);
        // `if (i>2) then weight := 1 else weight := 5-i` (:5404-5409).
        assert_eq!(CANNISTER_WEIGHT_MCANNON, [5, 4, 3, 1, 1, 1]);
    }

    /// Квирк одной ячейки: `rx1 = floor(r/4)` без `+1`
    /// (`misc.script:2649-2650` при `bAddRadius = False`).
    #[test]
    fn cell_radius_has_no_plus_one() {
        let f = |n: i64, d: i64| cell_radius(Fx::from_num(n) / Fx::from_num(d));
        assert_eq!(f(5, 4), 0, "1.25 тайла — одна ячейка");
        assert_eq!(f(399, 100), 0, "3.99 — всё ещё одна");
        assert_eq!(f(4, 1), 1, "ровно ячейка — окно 3×3");
        assert_eq!(f(15, 4), 0, "3.75 (гаубица без разброса) — одна ячейка");
        assert_eq!(f(8, 1), 2);
    }

    /// Порог 4:1 (`unit.script:5329`) и «пусто вокруг — стрелять можно».
    #[test]
    fn explosion_threshold_is_four_to_one() {
        let mut w = world();
        // Ячейка (2,2) — тайлы 8..11 по обеим осям; всё держим внутри неё,
        // иначе квирк одной ячейки съест часть кандидатов.
        let s = shooter(0, 30, 9, 0);
        assert!(
            explosion_ok(&w, &grid(&w), s, v(9, 9)),
            "никого вокруг: 0 >= 0 — стрелять можно"
        );
        body(&mut w, 0, 9, 9); // свой ровно в точке прицеливания
        assert!(
            !explosion_ok(&w, &grid(&w), s, v(9, 9)),
            "один свой, ноль врагов: 0 >= 4 ложно"
        );
        for _ in 0..3 {
            body(&mut w, 1, 9, 9);
        }
        assert!(!explosion_ok(&w, &grid(&w), s, v(9, 9)), "3 < 1*4");
        body(&mut w, 1, 9, 9);
        assert!(explosion_ok(&w, &grid(&w), s, v(9, 9)), "4 >= 1*4");
    }

    /// `dmgRad` гаубицы 3.75 против 1.25 у прочих (`unit.script:5307-5310`):
    /// свой в 2 тайлах от точки виден только гаубице.
    ///
    /// Обе проверки смотрят В ОДНУ ячейку (`cell_radius` = 0 и там, и там),
    /// поэтому разница чисто в круге, а не в окне ячеек.
    #[test]
    fn howitzer_radius_is_three_times_bigger() {
        let mut w = world();
        // Точка (9,9) и свой (9,11) лежат в одной ячейке (2,2) = тайлы 8..11.
        body(&mut w, 0, 9, 11);
        let sg = grid(&w);
        let cannon = shooter(0, 30, 9, 0);
        let howitzer = shooter(0, 30, 9, USAGE_MORTAR);
        assert!(
            explosion_ok(&w, &sg, cannon, v(9, 9)),
            "1.25 тайла до своего не достаёт — пушка стреляет"
        );
        assert!(
            !explosion_ok(&w, &sg, howitzer, v(9, 9)),
            "3.75 тайла своего накрывает — гаубица не стреляет"
        );
    }

    /// Веса кругов — единственное, чем картечь пушки отличается от картечи
    /// многостволки (`unit.script:5404-5415`). Свой в ДАЛЬНЕМ круге (вес 2 у
    /// пушки, 1 у многостволки), враг — в ближнем (4 против 5): у пушки
    /// 4 >= 2*4 ложно, у многостволки 5 >= 1*4 истинно.
    #[test]
    fn cannister_weights_split_cannon_and_multicannon() {
        let mut w = world();
        let (sx, sy) = (8i64, 9i64);
        // Враг — ТОЛЬКО в круге 0 (центр 8.75, радиус 0.47): 8.5 внутри него
        // и уже вне круга 1 (центр 9.5, радиус 0.94).
        let e = V2::new(Fx::from_num(17) / Fx::from_num(2), Fx::from_num(9));
        let id = w.spawn(1, 0, e);
        w.units[id.index as usize].pos = e;
        // Свой — ТОЛЬКО в круге 5 (центр 16.625, радиус 3.29): 18 внутри
        // него и уже вне круга 4 (центр 14.75, радиус 2.82).
        body(&mut w, 0, 18, 9);
        let sg = grid(&w);
        let east = v(1, 0);
        let cannon = shooter(0, sx, sy, 0);
        let multi = shooter(0, sx, sy, USAGE_MCANNON);
        let point = v(40, 9);
        assert!(
            !cannister_ok(&w, &sg, cannon, east, point, true),
            "пушка: враг 4, свой 2 — 4 >= 8 ложно"
        );
        assert!(
            cannister_ok(&w, &sg, multi, east, point, true),
            "многостволка: враг 5, свой 1 — 5 >= 4 истинно"
        );
    }

    /// `bCheckInFront = False` считает конус К ТОЧКЕ, а не по стволу
    /// (`unit.script:5347-5356`): развёрнутое на север орудие видит своего на
    /// востоке, только когда конус строится по направлению выстрела.
    #[test]
    fn cannister_direction_follows_the_flag() {
        let mut w = world();
        body(&mut w, 0, 9, 9);
        let sg = grid(&w);
        let s = shooter(0, 8, 9, 0);
        let north = v(0, -1);
        let point = v(40, 9);
        assert!(
            cannister_ok(&w, &sg, s, north, point, true),
            "конус по стволу (на север) своего на востоке не видит"
        );
        assert!(
            !cannister_ok(&w, &sg, s, north, point, false),
            "конус к точке (на восток) накрывает своего"
        );
    }
}
