//! Море, второй слой — морской бой (кирпич N-K81b, спека `docs/spec/naval.md`
//! §7): бортовой залп, корабль на линии огня, `explradius` цели.
//!
//! Планка сверки — **data**: числа берутся из оригинала со ссылкой
//! `файл:строка` (пути от `data\` Steam-копии), допуск ноль.

use sim::class::{
    UnitClass, WeaponClass, KIND_CANNONBALL, MATERIAL_SHIP, MEDIA_WATER, SHOT_BACK, SHOT_FORWARD,
    SHOT_LEFT, SHOT_RIGHT,
};
use sim::map::TAG_WATER;
use sim::scenario::{m1_classes, CLASS_PIKEMAN};
use sim::world::Order;
use sim::{Command, Fx, Map, Target, UnitId, World, NUM_RESOURCES, V2};

const CLASS_FRIGATE: u16 = 6;
const CLASS_GALLEY: u16 = 7;
const CLASS_CHAIKA: u16 = 8;
/// Безоружная мишень-корабль.
const CLASS_HULK: u16 = 9;

fn px(v: i64) -> Fx {
    Fx::from_num(v * 3) / 160
}

fn ratio(n: i64, d: i64) -> Fx {
    Fx::from_num(n) / Fx::from_num(d)
}

/// Корабельный ствол: `SetObjBaseWeapon(..., 0, 1800, 75, 400, 1650, ...)`
/// фрегата (unit.script:1966-1972) — урон 1800, пауза 75 кадров, окно
/// 7.5..30.94 тайла; `immediate` (без снаряда), чтобы попадание было в тот же
/// тик, либо `PPOINTTKOR` (weapon.script:343) — с проверкой линии огня.
fn gun(weapon_type: u16) -> WeaponClass {
    WeaponClass {
        damage: 1800,
        pause_ticks: 47,
        windup_ticks: 0,
        swap_ticks: [0; 3],
        range_min: px(400),
        idle_bonus: Fx::ZERO,
        range_max: px(1650),
        detect: px(1800),
        detect_min: Fx::ZERO,
        detect_max: Fx::from_num(100_000),
        kind: KIND_CANNONBALL,
        weapon_type,
        dispersion: Fx::ZERO,
        attmask: 0,
        shot_cost: [0; NUM_RESOURCES],
    }
}

/// Водный корпус: `media = water`, `material = ship`, скорость и доворот
/// фрегата, `rotatespeed = gc_obj_rotatespeed_ships = 2` (dmscript.global:628)
/// → `turn_step = 4.45` °/тик.
fn hull(sid: &str, weapon_type: u16) -> UnitClass {
    let mut c = m1_classes()[CLASS_PIKEMAN as usize].clone();
    c.sid = sid.into();
    c.media = MEDIA_WATER;
    c.material = MATERIAL_SHIP;
    c.maxhp = 12_000;
    c.weapon = None;
    c.weapons = vec![gun(weapon_type)];
    c.kmask = sim::class::mmask(MATERIAL_SHIP) | sim::class::mmask(sim::class::MATERIAL_BODY);
    c.speed = ratio(1125, 1000);
    c.move_turn_step = ratio(2225, 1000);
    c.move_step_interval_ms = 25;
    c.turn_step = ratio(4450, 1000);
    c.radius = px(90);
    c.price = [0; NUM_RESOURCES];
    c.nohungry = true;
    c.shot_direction = true;
    c.explradius = px(80);
    c
}

/// Фрегат — оба борта (`unit.script:1983-1987`), корпус `x ±0.7`,
/// `y −0.4..0.9`, `z −2..3.2` (objcustom.cfg:26815-26822).
fn frigate(weapon_type: u16) -> UnitClass {
    let mut c = hull("frigate", weapon_type);
    c.shot_sectors = SHOT_LEFT | SHOT_RIGHT;
    c.custom_aabb = Some([
        -ratio(7, 10),
        ratio(7, 10),
        -ratio(4, 10),
        ratio(9, 10),
        -Fx::from_num(2),
        ratio(16, 5),
    ]);
    c
}

/// Галера — только нос (`unit.script:1953-1957`).
fn galley() -> UnitClass {
    let mut c = hull("galley", sim::weapon::WEAPON_NONE);
    c.shot_sectors = SHOT_FORWARD;
    c
}

/// Чайка — нос и корма (`unit.script:2026-2029`).
fn chaika() -> UnitClass {
    let mut c = hull("chaika", sim::weapon::WEAPON_NONE);
    c.shot_sectors = SHOT_FORWARD | SHOT_BACK;
    c
}

fn hulk() -> UnitClass {
    let mut c = hull("hulk", sim::weapon::WEAPON_NONE);
    c.weapons.clear();
    c.kmask = 0;
    c.shot_direction = false;
    c
}

fn classes(frigate_weapon: u16) -> Vec<UnitClass> {
    let mut v = m1_classes();
    assert_eq!(v.len(), CLASS_FRIGATE as usize);
    v.push(frigate(frigate_weapon));
    v.push(galley());
    v.push(chaika());
    v.push(hulk());
    v
}

/// Сплошное море 64×64.
fn sea() -> Map {
    let mut map = Map::open(64, 64);
    for hz in 0..128 {
        for hx in 0..128 {
            map.set_tag_both(hx, hz, TAG_WATER);
        }
    }
    map
}

fn east() -> V2 {
    V2::new(Fx::ONE, Fx::ZERO)
}

/// Стрелок класса `class` курсом на восток и мишень в 10 тайлах по носу.
fn duel(class: u16, frigate_weapon: u16) -> (World, UnitId, UnitId) {
    duel_at(class, frigate_weapon, Map::tile_center(30, 30))
}

/// То же с мишенью в произвольной точке.
fn duel_at(class: u16, frigate_weapon: u16, at: V2) -> (World, UnitId, UnitId) {
    let mut w = World::new(5, sea(), classes(frigate_weapon));
    let s = w.spawn(0, class, Map::tile_center(20, 30));
    let t = w.spawn(1, CLASS_HULK, at);
    w.units[s.index as usize].facing = east();
    w.units[t.index as usize].facing = east();
    w.step(&[Command::Attack {
        units: vec![s],
        target: Target::Unit(t),
    }]);
    (w, s, t)
}

fn hp(w: &World, id: UnitId) -> i32 {
    w.unit(id).map_or(0, |u| u.hp)
}

/// Полные hp мишени — до первого залпа (он может лечь уже в тик приказа).
fn full_hp(w: &World, id: UnitId) -> i32 {
    w.unit(id).map_or(0, |u| w.classes[u.class as usize].maxhp)
}

// ---- §7.1 бортовой залп ---------------------------------------------------

/// Фрегат по цели прямо по носу доворачивает на траверз. Угол от
/// up = −X равен 180°, первым проходит левый борт (unit.script:8245–8247).
/// Поворот +90° даёт курс −Z. До конца доворота залпа нет (:8260).
#[test]
fn frigate_turns_broadside_before_the_first_shot() {
    let (mut w, s, t) = duel(CLASS_FRIGATE, sim::weapon::WEAPON_NONE);
    let full = full_hp(&w, t);
    for _ in 0..5 {
        w.step(&[]);
    }
    assert_eq!(hp(&w, t), full, "во время доворота залпа нет");
    let f = w.unit(s).unwrap().facing;
    assert!(
        f.y < Fx::ZERO && f.x > Fx::ZERO,
        "курс уходит от востока к северу: {f:?}"
    );
    for _ in 0..60 {
        w.step(&[]);
    }
    let f = w.unit(s).unwrap().facing;
    assert!(f.y < -ratio(95, 100), "траверз: нос на север, {f:?}");
    assert!(hp(&w, t) < full, "после доворота — залп");
    assert!(
        (w.unit(s).unwrap().pos - Map::tile_center(20, 30)).len() < ratio(1, 2),
        "цель в дальности — корабль не подходил"
    );
}

/// Галера (только нос) бьёт носом: курс на цель, доворота нет, залп сразу.
#[test]
fn galley_fires_over_the_bow_without_turning() {
    let (mut w, s, t) = duel(CLASS_GALLEY, sim::weapon::WEAPON_NONE);
    let full = full_hp(&w, t);
    for _ in 0..3 {
        w.step(&[]);
    }
    assert_eq!(w.unit(s).unwrap().facing, east());
    assert!(hp(&w, t) < full, "залп без доворота");
}

/// Чайка (нос и корма, `unit.script:2026-2029`): цель по носу встречает нос,
/// цель по корме — корма; ни в том, ни в другом случае доворота нет и залп
/// ложится сразу (сходящееся чтение ветки `bshotback`, см.
/// `sim::naval::broadside_facing`).
#[test]
fn chaika_presents_the_nearer_end() {
    for at in [Map::tile_center(30, 30), Map::tile_center(10, 30)] {
        let (mut w, s, t) = duel_at(CLASS_CHAIKA, sim::weapon::WEAPON_NONE, at);
        let full = full_hp(&w, t);
        for _ in 0..3 {
            w.step(&[]);
        }
        assert_eq!(
            w.unit(s).unwrap().facing,
            east(),
            "цель {at:?}: курс не менялся"
        );
        assert!(hp(&w, t) < full, "цель {at:?}: залп без доворота");
    }
    // Цель на траверзе — четверть оборота кормой к ней (задняя полусфера
    // начинается ровно на траверзе: `dot > cos 90` ложно).
    let (mut w, s, t) = duel_at(
        CLASS_CHAIKA,
        sim::weapon::WEAPON_NONE,
        Map::tile_center(20, 40),
    );
    let full = full_hp(&w, t);
    for _ in 0..60 {
        w.step(&[]);
    }
    let f = w.unit(s).unwrap().facing;
    assert!(
        f.y < -ratio(95, 100),
        "корма на юг к цели: нос на север, {f:?}"
    );
    assert!(hp(&w, t) < full);
}

/// Чистая таблица секторов — [`sim::naval::broadside_facing`].
#[test]
fn broadside_table_matches_the_script() {
    let n = |x: i64, y: i64| V2::new(Fx::from_num(x), Fx::from_num(y)).norm();
    let bf = sim::naval::broadside_facing;
    let both = SHOT_LEFT | SHOT_RIGHT;
    // unit.script:7634–7649,8241–8255. При нулевом Cross(up,t).y
    // оба осевых направления выбирают +90° (левый борт).
    for dir in [n(1, 0), n(-1, 0), n(0, 1), n(0, -1)] {
        for target in [dir, V2::new(-dir.x, -dir.y)] {
            assert_eq!(bf(both, dir, target), V2::new(target.y, -target.x));
        }
    }
    assert_eq!(
        bf(both, east(), n(0, -1)),
        east(),
        "цель на −Z: vecangle < 0, уже на борту"
    );
    assert_eq!(
        bf(both, east(), n(0, 1)),
        east(),
        "цель на +Z: vecangle > 0, уже на борту"
    );
    // Сходимость: после шага доворота требование не меняет знак.
    let step = bf(both, east(), n(1, 0));
    let mid = (east() + step).norm();
    assert_eq!(bf(both, mid, n(1, 0)), step, "на полпути — тот же курс");
    // Только нос: курс на цель.
    assert_eq!(bf(SHOT_FORWARD, east(), n(0, 1)), n(0, 1));
    // Нос и корма: в передней полусфере — нос, в задней (от траверза
    // включительно) — корма.
    let fb = SHOT_FORWARD | SHOT_BACK;
    assert_eq!(bf(fb, east(), n(1, 0)), east());
    assert_eq!(bf(fb, east(), n(1, 1)), n(1, 1));
    assert_eq!(bf(fb, east(), n(-1, 0)), east(), "корма уже к цели");
    assert_eq!(
        bf(fb, east(), n(-1, 1)),
        n(1, -1),
        "корма к цели за траверзом"
    );
    assert_eq!(
        bf(fb, east(), n(0, 1)),
        n(0, -1),
        "ровно на траверзе — корма"
    );
    // Секторов нет — угол не меняется.
    assert_eq!(bf(0, east(), n(0, 1)), n(0, 1));
}

// ---- §7.3 свой на линии огня ------------------------------------------------

/// unit.inc/ontagstates.inc:746–774. Первичный луч идёт к центру,
/// вторичный — к прицелу с поправкой по курсу. На втором луче
/// расходуется только бросок высоты, до оплаты и разброса.
#[test]
fn ship_target_uses_the_tag_position_and_second_ray() {
    for blocked in [false, true] {
        let mut classes = classes(sim::weapon::W_PPOINTTKOR);
        let gun = &mut classes[CLASS_FRIGATE as usize].weapons[0];
        gun.shot_cost[0] = 1;
        let target = &mut classes[CLASS_HULK as usize];
        target.sid = "frigate".into();
        target.explmedia = sim::class::EXPLMEDIA_SHIP;
        // Коробка препятствия задаётся независимо от .prop фрегата.
        let mut obstacle = hulk();
        let half = ratio(1, 10);
        obstacle.custom_aabb = Some([-half, half, -Fx::ONE, Fx::ONE, -half, half]);
        let blocker_class = classes.len() as u16;
        classes.push(obstacle);

        let mut w = World::new(5, sea(), classes);
        let from = V2::from_int(20, 30);
        let to = V2::from_int(30, 30);
        let shooter = w.spawn(0, CLASS_FRIGATE, from);
        let victim = w.spawn(1, CLASS_HULK, to);
        w.units[shooter.index as usize].facing = V2::from_int(0, -1);
        w.units[victim.index as usize].facing = east();
        w.units[victim.index as usize].search_enemy = false;
        if blocked {
            let pos = V2::from_int(25, 30) + V2::new(Fx::ZERO, ratio(3, 10));
            let ally = w.spawn(0, blocker_class, pos);
            w.units[ally.index as usize].search_enemy = false;
        }
        w.set_resources(0, [100; NUM_RESOURCES]);
        let mut rng = w.rng.clone();
        let roll = Fx::from_bits((rng.next_u64() >> 32) as i64);
        w.step(&[Command::Attack {
            units: vec![shooter],
            target: Target::Unit(victim),
        }]);
        assert_eq!(w.rng, rng);
        let unit = w.unit(shooter).unwrap();
        if blocked {
            assert_eq!(w.resources(0)[0], 100);
            assert_eq!(unit.cooldown, 20);
            assert!(unit.chase.is_none());
            assert!(!matches!(unit.order, Order::Attack { .. }));
            assert_eq!(sim::projectile::alive(&w), 0);
        } else {
            assert_eq!(w.resources(0)[0], 99);
            let p = w.projectiles.iter().find(|p| p.alive).unwrap();
            assert_eq!(p.weapon, sim::weapon::W_NUCL2PKOR);
            assert_eq!(p.dest, to + V2::new(Fx::ZERO, ratio(6, 10)));
            assert_eq!(p.dest_y, (Fx::lit("0.05") + roll * Fx::lit("0.075")) / 2);
            assert_eq!(p.target, None);
        }
    }
}

#[test]
fn point_fire_uses_surface_height_without_a_target_roll() {
    let mut classes = classes(sim::weapon::W_PPOINTTKOR);
    classes[CLASS_FRIGATE as usize].weapons[0].dispersion = Fx::ONE;
    let mut w = World::new(5, sea(), classes);
    let from = V2::from_int(20, 30);
    let point = V2::from_int(30, 30);
    w.map.set_height(30, 30, Fx::ONE);
    let shooter = w.spawn(0, CLASS_FRIGATE, from);
    w.units[shooter.index as usize].facing = V2::from_int(0, -1);
    let mut rng = w.rng.clone();
    // weapon.script:625–646. Два броска XZ, без броска высоты.
    rng.next_u64();
    rng.next_u64();
    // Проверяем исполнителя уже установленного приказа.
    // player.script:2456–2463 фильтрует ручной ввод по bartprepare.
    w.units[shooter.index as usize].order = Order::AttackPoint { point };
    w.step(&[]);
    assert_eq!(w.rng, rng);
    let p = w.projectiles.iter().find(|p| p.alive).unwrap();
    assert_ne!(p.dest, point);
    assert_ne!(w.map.surface_height_at(p.dest), Fx::ONE);
    assert_eq!(p.dest_y, Fx::ONE);
}

/// Союзный корабль между стрелком и целью держит луч (`_misc_IsBuildingInRay`,
/// misc.script:2337-2346, корпус `CustomAABB`): выстрела нет, приказ снят
/// (`_unit_TryAttack`, unit.script:8262-8278). Вражеский — не мешает.
#[test]
fn allied_ship_on_the_line_of_fire_blocks_the_shot() {
    let run = |owner: u8| -> (bool, bool) {
        let mut w = World::new(5, sea(), classes(sim::weapon::W_PPOINTTKOR));
        let s = w.spawn(0, CLASS_FRIGATE, Map::tile_center(20, 30));
        let t = w.spawn(1, CLASS_HULK, Map::tile_center(30, 30));
        let block = w.spawn(owner, CLASS_FRIGATE, Map::tile_center(25, 30));
        w.units[block.index as usize].facing = V2::new(Fx::ZERO, -Fx::ONE);
        w.units[block.index as usize].search_enemy = false;
        w.units[s.index as usize].facing = V2::new(Fx::ZERO, -Fx::ONE);
        w.step(&[Command::Attack {
            units: vec![s],
            target: Target::Unit(t),
        }]);
        let mut fired = false;
        for _ in 0..80 {
            w.step(&[]);
            if sim::projectile::alive(&w) > 0 {
                fired = true;
            }
        }
        let attacking = matches!(w.unit(s).unwrap().order, Order::Attack { .. });
        (fired, attacking)
    };
    let (fired, attacking) = run(0);
    assert!(!fired, "свой корпус на линии — залпа нет");
    assert!(
        !attacking,
        "приказ атаки снят (`_unit_RemoveOrder`, :8276-8277)"
    );
    let (fired, _) = run(1);
    assert!(fired, "вражеский корпус луч не держит (`:2339`)");
}
