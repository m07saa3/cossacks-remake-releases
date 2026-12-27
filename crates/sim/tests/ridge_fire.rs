//! M4-ridge-fire §§4,7. Проверка на фактическом ударе и при автопоиске.

use sim::scenario::{self, CLASS_MUSKETEER, CLASS_PIKEMAN};
use sim::{Command, Fx, Map, Order, Target, UnitId, World, V2};

fn world() -> (World, UnitId, UnitId) {
    let mut w = World::new(7, Map::open(32, 32), scenario::m1_classes());
    w.set_resources(0, [100; sim::NUM_RESOURCES]);
    let gun = w.spawn(0, CLASS_MUSKETEER, V2::from_int(2, 5));
    let target = w.spawn(1, CLASS_PIKEMAN, V2::from_int(14, 5));
    w.units[target.index as usize].search_enemy = false;
    let u = &mut w.units[gun.index as usize];
    u.facing = V2::from_int(1, 0);
    u.search_timer = 0;
    (w, gun, target)
}

fn strike(w: &mut World, gun: UnitId) {
    for _ in 0..50 {
        let u = w.unit(gun).unwrap();
        if u.cooldown > 0 || u.strike_seq > 0 {
            return;
        }
        w.step(&[]);
    }
    panic!("ожидался удар либо отказ");
}

#[test]
fn locked_shot_rechecks_after_windup_without_cost_or_strike() {
    let (mut w, gun, target) = world();
    let hp = w.unit(target).unwrap().hp;
    let before = w.resources(0);
    w.step(&[Command::Attack {
        units: vec![gun],
        target: target.into(),
    }]);
    assert!(w.unit(gun).unwrap().clip_ticks > 0);
    w.map.set_height(8, 5, Fx::from_num(3));
    strike(&mut w, gun);
    let u = w.unit(gun).unwrap();
    assert_eq!(u.cooldown, 20);
    assert_eq!(u.order, Order::Idle);
    assert_eq!(u.chase, None);
    assert_eq!(u.attack_state, None);
    assert_eq!(u.strike_seq, 0);
    assert_eq!(w.resources(0), before);
    assert_eq!(w.unit(target).unwrap().hp, hp);
    assert!(w.projectile_impacts.is_empty());
    assert!(w.projectiles.is_empty());
}

#[test]
fn point_rejected_before_ammo_and_effect() {
    let (mut w, gun, _) = world();
    w.classes[CLASS_MUSKETEER as usize].bartprepare = true;
    w.map.set_height(8, 5, Fx::from_num(3));
    let before = w.resources(0);
    w.step(&[Command::AttackPoint {
        units: vec![gun],
        point: V2::from_int(14, 5),
    }]);
    strike(&mut w, gun);
    let u = w.unit(gun).unwrap();
    assert_eq!(u.order, Order::Idle);
    assert_eq!(u.cooldown, 20);
    assert_eq!(u.strike_seq, 0);
    assert_eq!(w.resources(0), before);
    assert!(w.projectile_impacts.is_empty());
}

#[test]
fn autosearch_finds_open_target_and_melee_ignores_terrain() {
    let (mut w, gun, hidden) = world();
    w.map.set_height(8, 5, Fx::from_num(3));
    let open = w.spawn(1, CLASS_PIKEMAN, V2::from_int(10, 15));
    w.units[open.index as usize].search_enemy = false;
    w.step(&[]);
    assert_eq!(w.unit(gun).unwrap().chase, Some(Target::Unit(open)));
    let hp = w.unit(hidden).unwrap().hp;
    strike(&mut w, gun);
    assert_eq!(w.unit(gun).unwrap().strike_seq, 1);
    assert_eq!(w.unit(hidden).unwrap().hp, hp);

    let (mut w, gun, target) = world();
    w.units[gun.index as usize].class = CLASS_PIKEMAN;
    w.units[target.index as usize].pos = V2::from_int(4, 5);
    w.map.set_height(3, 5, Fx::from_num(3));
    w.step(&[Command::Attack {
        units: vec![gun],
        target: target.into(),
    }]);
    strike(&mut w, gun);
    assert_eq!(w.unit(gun).unwrap().strike_seq, 1);
}

#[test]
fn high_ground_does_not_hide_a_target_below_the_muzzle() {
    let (mut w, gun, target) = world();
    w.map.set_height(2, 5, Fx::from_num(9));
    w.map.set_height(8, 5, Fx::from_num(3));
    let hp = w.unit(target).unwrap().hp;
    w.step(&[Command::Attack {
        units: vec![gun],
        target: target.into(),
    }]);
    strike(&mut w, gun);
    assert_eq!(w.unit(gun).unwrap().strike_seq, 1);
    assert!(w.target_hp(target.into()) < hp);
}
