use super::*;
use crate::classgen::{self, BuildingDb};
use crate::economy::{RES_COAL, RES_IRON};
use crate::scenario::{self, CLASS_MUSKETEER};
use crate::weapon::{W_NUCL2PTOW, W_PPOINTTTOW, W_PUSSTRELA, W_PUSSTRELA1, W_SHOTTOWER};
use crate::{projectile, snapshot, Command, Map, Target};

fn ray(angle: Fx) -> V2 {
    crate::rotate::rotate_y(Fx::ONE, -angle)
}

#[test]
fn all_tower_sectors_are_open_at_both_ends() {
    // game/var/objcustom.cfg:11041–11098,22892–22957,25717–25798,42466–42499.
    for (sid, count) in [("eurtow", 7), ("turtow", 8), ("rustow", 10), ("porpor", 4)] {
        let table = ports(sid);
        assert_eq!(table.len(), count);
        assert_eq!(candidates(table, V2::ZERO), 0);
        assert_eq!(candidates(table, V2::from_int(1, 0)), 0);
        for (index, point) in table.iter().enumerate() {
            let [min, max] = point.sector;
            let mask = table.iter().enumerate().fold(0, |m, (i, p)| {
                if p.sector == point.sector {
                    m | (1 << i)
                } else {
                    m
                }
            });
            for (angle, inward) in [(min, 1), (max, -1)] {
                let edge = ray(angle);
                let side = V2::new(-edge.y, edge.x).scale(Fx::DELTA * inward * 2);
                assert_eq!(candidates(table, edge), 0, "{sid} {angle}");
                assert_eq!(candidates(table, edge + side), mask, "{sid} {angle}");
                let across = candidates(table, edge - side);
                assert_ne!(across, 0, "{sid} {angle}");
                assert_eq!(across & mask, 0, "{sid} {angle}");
            }
            assert_eq!(candidates(table, ray((min + max) / 2)), mask);
            assert_ne!(mask & (1 << index), 0);
            assert_eq!(mask.count_ones(), if sid == "turtow" { 2 } else { 1 });
        }
    }
    for (sid, mask) in [("eurtow", 1), ("turtow", 3), ("rustow", 2), ("porpor", 1)] {
        assert_eq!(candidates(ports(sid), V2::from_int(1, 1)), mask);
    }
    assert_eq!(candidates(&EURTOW, ray(Fx::from_num(350))), 1 << 5);
    assert_eq!(candidates(&EURTOW, ray(Fx::from_num(10))), 1 << 6);
    assert_eq!(EURTOW[5].offset, EURTOW[6].offset);
    assert_eq!(EURTOW[5].height, EURTOW[6].height);
    assert!(ports("spapor").is_empty());
}

fn supplied() -> Option<(World, BuildingDb)> {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/buildings.ron");
    if !path.exists() {
        eprintln!("ПРОПУСК: отсутствует extracted/buildings.ron");
        return None;
    }
    let db = BuildingDb::load(&path).unwrap();
    let mut w = World::new(1, Map::open(64, 64), scenario::m1_classes())
        .with_building_classes(classgen::build_buildings(&db));
    w.set_resources(0, [100; crate::NUM_RESOURCES]);
    Some((w, db))
}

fn place(w: &mut World, sid: &str, pos: V2) -> BuildingId {
    let class = classgen::building_index(&w.building_classes, sid).unwrap();
    w.place_building_forced(0, class, pos).unwrap()
}

fn enemy(w: &mut World, pos: V2) -> Target {
    let unit = w.spawn(1, CLASS_MUSKETEER, pos);
    w.unit_mut(unit).unwrap().search_enemy = false;
    Target::Unit(unit)
}

#[test]
fn supplied_classes_skip_the_nearest_closed_target() {
    let Some((world, db)) = supplied() else {
        return;
    };
    // unit.script:2158–2165,2227–2234,2543–2551. Все нации, в том числе
    // варианты с отдельным индексом класса для одной и той же постройки.
    for (cid, sid) in db.buildings.keys() {
        let index = classgen::building_index_for(&world.building_classes, *cid, sid).unwrap();
        let class = &world.building_classes[index as usize];
        if class
            .weapon
            .as_ref()
            .is_some_and(|wp| wp.weapon_type == W_PPOINTTTOW)
        {
            assert!(!ports(sid).is_empty(), "{cid} {sid}");
        }
        if !ports(sid).is_empty() {
            let wp = class.weapon.as_ref().unwrap();
            assert_eq!(wp.weapon_type, W_PPOINTTTOW);
            // unit.script:2158–2165,2227–2234,2241–2255. Присваивания
            // commonrus и commontur перекрывают базовые данные башни.
            let (pause, dispersion, iron, coal) = match sid.as_str() {
                "porpor" => (175, "1.875", 10, 30),
                "rustow" => (188, "2.34375", 10, 30),
                "turtow" => (313, "1.875", 15, 40),
                _ => (250, "1.875", 10, 30),
            };
            assert_eq!(wp.dispersion, Fx::lit(dispersion));
            assert_eq!(wp.pause_ticks, pause);
            assert_eq!(wp.shot_cost[RES_IRON as usize], iron);
            assert_eq!(wp.shot_cost[RES_COAL as usize], coal);
            assert!(class.bartprepare);
        }
    }
    for sid in ["eurtow", "turtow", "rustow", "porpor", "misblg", "misblg2"] {
        let mut w = world.clone();
        let id = place(&mut w, sid, V2::from_int(20, 20));
        let base = w.building(id).unwrap().pos();
        let hidden = enemy(&mut w, base + V2::from_int(12, 0));
        w.step(&[]);
        assert_eq!(w.building(id).unwrap().chase, None, "{sid}");
        assert_eq!(w.resources(0)[RES_IRON as usize], 100);
        assert!(w.projectile_impacts.is_empty());
        assert!(w.tower_shots.is_empty());
        assert!(w.blockhouse_shots.is_empty());
        let clear = enemy(&mut w, base + V2::from_int(10, 10));
        w.step(&[]);
        assert_eq!(w.building(id).unwrap().chase, Some(clear), "{sid}");
        assert_eq!(
            w.target_hp(hidden),
            world.classes[CLASS_MUSKETEER as usize].maxhp
        );
        if ports(sid).is_empty() {
            assert_eq!(w.blockhouse_shots.len(), 1);
        } else {
            assert_eq!(w.tower_shots.len(), 1);
        }
    }
}

#[test]
fn every_tower_boundary_rejects_an_order_but_both_sides_fire() {
    let Some((world, _)) = supplied() else { return };
    for sid in ["eurtow", "turtow", "rustow", "porpor"] {
        let mut w = world.clone();
        let id = place(&mut w, sid, V2::from_int(20, 20));
        let base = w.building(id).unwrap().pos();
        let class = w.building(id).unwrap().class as usize;
        let wp = w.building_classes[class].weapon.as_mut().unwrap();
        wp.dispersion = Fx::ZERO;
        let pause = wp.pause_ticks;
        let price = wp.shot_cost;
        let mut edges = Vec::new();
        for port in ports(sid) {
            if !edges.contains(&port.sector[0]) {
                edges.push(port.sector[0]);
            }
        }
        for edge in edges {
            for shift in [-1, 0, 1] {
                let mut trial = w.clone();
                let delta = ray(edge + Fx::from_num(shift)).scale(Fx::from_num(15));
                let point = base + delta;
                trial.step(&[Command::AttackPointBuildings {
                    buildings: vec![id],
                    point,
                }]);
                let b = trial.building(id).unwrap();
                let resources = trial.resources(0);
                assert_eq!(resources[RES_IRON as usize], 100 - price[RES_IRON as usize]);
                assert_eq!(resources[RES_COAL as usize], 100 - price[RES_COAL as usize]);
                if shift == 0 {
                    assert_eq!(b.attack_point, None);
                    assert_eq!(b.cooldown, 0);
                    assert!(trial.tower_shots.is_empty());
                    assert!(trial.projectiles.is_empty());
                    assert!(trial.projectile_impacts.is_empty());
                } else {
                    assert_eq!(b.attack_point, Some(point));
                    assert_eq!(b.cooldown, pause);
                    let [shot] = trial.tower_shots.as_slice() else {
                        panic!("{sid} {edge} {shift}")
                    };
                    assert_ne!(candidates(ports(sid), delta) & (1 << shot.port), 0);
                    assert_eq!(shot.start, base + ports(sid)[shot.port as usize].offset);
                    assert_eq!(trial.projectiles.len(), 3);
                }
            }
        }
    }
}

#[test]
fn a_missing_table_passes_the_search_predicate_but_fails_the_tag() {
    let mut class = scenario::m1_tower_class();
    class.sid = "custom".into();
    let mut w =
        World::new(1, Map::open(64, 64), scenario::m1_classes()).with_building_classes(vec![class]);
    w.set_resources(0, [100; crate::NUM_RESOURCES]);
    let id = place(&mut w, "custom", V2::from_int(20, 20));
    let base = w.building(id).unwrap().pos();
    let victim = enemy(&mut w, base + V2::from_int(10, 10));
    w.building_mut(id).unwrap().cooldown = 2;
    w.step(&[]);
    assert_eq!(w.building(id).unwrap().chase, Some(victim));
    w.step(&[]);
    assert_eq!(w.building(id).unwrap().chase, None);
    assert_eq!(w.building(id).unwrap().cooldown, 0);
    assert_eq!(w.resources(0)[RES_IRON as usize], 90);
    assert_eq!(w.resources(0)[RES_COAL as usize], 70);
    assert!(
        w.projectiles.is_empty() && w.projectile_impacts.is_empty() && w.tower_shots.is_empty()
    );
}

#[test]
fn point_and_moving_target_recheck_sector_after_payment() {
    let Some((world, _)) = supplied() else { return };
    for sid in ["eurtow", "turtow", "rustow", "porpor"] {
        let mut w = world.clone();
        let id = place(&mut w, sid, V2::from_int(20, 20));
        let base = w.building(id).unwrap().pos();
        let point = base + V2::from_int(15, 0);
        let (iron, coal) = if sid == "turtow" { (15, 40) } else { (10, 30) };
        let mut poor = w.resources(0);
        poor[RES_COAL as usize] = 29;
        w.set_resources(0, poor);
        w.step(&[Command::AttackPointBuildings {
            buildings: vec![id],
            point,
        }]);
        assert_eq!(w.building(id).unwrap().attack_point, Some(point));
        assert_eq!(w.resources(0), poor);
        w.set_resources(0, [100; crate::NUM_RESOURCES]);
        w.step(&[]);
        assert_eq!(w.building(id).unwrap().attack_point, None);
        assert_eq!(w.building(id).unwrap().cooldown, 0);
        assert_eq!(w.resources(0)[RES_IRON as usize], 100 - iron);
        assert_eq!(w.resources(0)[RES_COAL as usize], 100 - coal);
        assert!(
            w.projectiles.is_empty() && w.projectile_impacts.is_empty() && w.tower_shots.is_empty()
        );

        let victim = enemy(&mut w, base + V2::from_int(10, 10));
        w.building_mut(id).unwrap().cooldown = 2;
        w.step(&[]);
        assert_eq!(w.building(id).unwrap().chase, Some(victim));
        w.unit_mut(victim.unit().unwrap()).unwrap().pos = point;
        w.step(&[]);
        assert_eq!(w.building(id).unwrap().chase, None);
        assert_eq!(w.building(id).unwrap().cooldown, 0);
        assert_eq!(w.resources(0)[RES_IRON as usize], 100 - 2 * iron);
        assert_eq!(w.resources(0)[RES_COAL as usize], 100 - 2 * coal);
        assert!(
            w.projectiles.is_empty() && w.projectile_impacts.is_empty() && w.tower_shots.is_empty()
        );

        let store = place(&mut w, "eursto", base + V2::from_int(7, 0));
        w.set_resources(0, [100; crate::NUM_RESOURCES]);
        assert_eq!(
            crate::ray::building_in_ray(&w, 0, Some(id.index), base, point),
            Some(store),
            "{sid}"
        );
        w.step(&[Command::AttackPointBuildings {
            buildings: vec![id],
            point,
        }]);
        assert_eq!(w.building(id).unwrap().cooldown, 20, "{sid}");
        assert_eq!(w.building(id).unwrap().attack_point, None);
        assert_eq!(w.resources(0)[RES_IRON as usize], 100);
        assert_eq!(w.resources(0)[RES_COAL as usize], 100);
        assert!(
            w.projectiles.is_empty() && w.projectile_impacts.is_empty() && w.tower_shots.is_empty()
        );
    }
}

#[test]
fn four_independent_choices_share_one_destination_and_inherit_root_xyz() {
    let Some((world, _)) = supplied() else { return };
    for sid in ["eurtow", "turtow", "rustow", "porpor"] {
        let mut w = world.clone();
        let id = place(&mut w, sid, V2::from_int(20, 20));
        let base = w.building(id).unwrap().pos();
        let class = w.building(id).unwrap().class as usize;
        w.building_classes[class]
            .weapon
            .as_mut()
            .unwrap()
            .dispersion = Fx::ZERO;
        for x in 18..=32 {
            for z in 18..=32 {
                w.map.set_height(x, z, Fx::from_num(3));
            }
        }
        let dest = base + V2::from_int(10, 10);
        let mask = candidates(ports(sid), dest - base);
        let mut oracle = w.clone();
        let [root, first, second, flash] =
            [(); 4].map(|_| choose(mask, projectile::random_unit(&mut oracle)));
        if sid == "turtow" {
            assert_ne!(root, flash);
        }
        let cmd = Command::AttackPointBuildings {
            buildings: vec![id],
            point: dest,
        };
        let mut restored = snapshot::load(&snapshot::save(&w).unwrap()).unwrap();
        w.step(std::slice::from_ref(&cmd));
        restored.step(&[cmd]);
        assert_eq!(w.rng, oracle.rng);
        assert_eq!(snapshot::state_hash(&w), snapshot::state_hash(&restored));
        let [shot] = w.tower_shots.as_slice() else {
            panic!("ожидается один SHOTTOWER")
        };
        let table = ports(sid);
        assert_eq!(shot.building, id);
        assert_eq!(shot.weapon, W_SHOTTOWER);
        assert_eq!(shot.port as usize, flash);
        assert_eq!(shot.start, base + table[flash].offset);
        assert_eq!(shot.height, Fx::from_num(3) + table[flash].height);
        assert_eq!(shot.dest, dest);
        assert_eq!(w.projectile_impacts.len(), 2);
        assert_eq!(w.projectile_impacts[0].weapon, W_PPOINTTTOW);
        assert_eq!(w.projectile_impacts[0].at, base + table[root].offset);
        assert_eq!(w.projectile_impacts[1].weapon, W_SHOTTOWER);
        assert_eq!(w.projectile_impacts[1].at, shot.start);
        assert_eq!(w.projectiles.len(), 3);
        for (p, (weapon, index)) in w.projectiles.iter().zip([
            (W_PUSSTRELA, first),
            (W_PUSSTRELA1, second),
            (W_NUCL2PTOW, root),
        ]) {
            assert_eq!(p.weapon, weapon);
            assert_eq!(p.start, base + table[index].offset);
            assert_eq!(p.start_y, Fx::from_num(3) + table[index].height);
            assert_eq!(p.dest, dest);
            assert_eq!(p.target, None);
            assert_eq!(
                p.fuse,
                w.weapons[weapon as usize].flight_ticks((dest - p.start).len())
            );
            assert_eq!(p.height_at(&w.weapons, Fx::ZERO), p.start_y);
        }
        if sid == "porpor" {
            assert_eq!(shot.height, Fx::from_num(3) + Fx::lit("2.79141807556152"));
        }
        let mut after = snapshot::load(&snapshot::save(&w).unwrap()).unwrap();
        assert_eq!(after.tower_shots, w.tower_shots);
        let hash = snapshot::state_hash(&after);
        after.tower_shots.clear();
        assert_ne!(snapshot::state_hash(&after), hash);
        w.step(&[]);
        restored.step(&[]);
        assert!(w.tower_shots.is_empty());
        assert_eq!(snapshot::state_hash(&w), snapshot::state_hash(&restored));
    }
}

#[test]
fn dispersion_selects_the_new_sector_and_keeps_the_old_mask_on_a_boundary() {
    let Some((mut w, _)) = supplied() else { return };
    let id = place(&mut w, "eurtow", V2::from_int(20, 20));
    let base = w.building(id).unwrap().pos();
    // 15° отделяет точки 6 и 0 (objcustom.cfg:11042–11049,11090–11097).
    let aim = base + V2::from_int(15, 4);
    let mut volley = Volley::prepare(&w, id, aim, Fx::ZERO).unwrap();
    assert_eq!(volley.mask, 1 << 6);
    volley.adjust(base + ray(Fx::from_num(15)));
    assert_eq!(volley.mask, 1 << 6);
    let mut oracle = w.clone();
    let dest = projectile::apply_dispersion(&mut oracle, base, aim, Fx::lit("1.875"));
    assert_eq!(candidates(&EURTOW, dest - base), 1);
    for _ in 0..4 {
        projectile::random_unit(&mut oracle);
    }
    w.step(&[Command::AttackPointBuildings {
        buildings: vec![id],
        point: aim,
    }]);
    assert_eq!(w.rng, oracle.rng);
    let [shot] = w.tower_shots.as_slice() else {
        panic!("ожидается один SHOTTOWER")
    };
    assert_eq!(shot.dest, dest);
    assert_eq!(shot.port, 0);
    for p in &w.projectiles {
        assert_eq!(p.dest, dest);
        assert_eq!(p.start, base + EURTOW[0].offset);
        assert_eq!(p.start_y, EURTOW[0].height);
    }
}

#[test]
fn simultaneous_tower_shots_replay_once_and_survive_reused_slots() {
    let Some((world, _)) = supplied() else { return };
    let mut replay = scenario::battle(1, 60, 7);
    replay.map = world.map;
    replay.building_classes = world.building_classes;
    let class = classgen::building_index(&replay.building_classes, "turtow").unwrap();
    let positions = [V2::from_int(16, 16), V2::from_int(40, 16)];
    replay.commands = positions
        .into_iter()
        .map(|pos| {
            (
                0,
                Command::PlaceBuilding {
                    owner: 0,
                    class,
                    pos,
                },
            )
        })
        .collect();
    replay.commands.push((
        1,
        Command::AttackPointBuildings {
            buildings: vec![
                BuildingId {
                    index: 0,
                    generation: 0,
                },
                BuildingId {
                    index: 1,
                    generation: 0,
                },
            ],
            point: V2::from_int(28, 28),
        },
    ));
    let mut launches = Vec::new();
    let mut w = replay.run_with(|tick, w| {
        for shot in &w.tower_shots {
            launches.push((tick, *shot));
        }
    });
    assert_eq!(launches.len(), 2);
    assert_eq!(launches[0].0, 1);
    assert_eq!(launches[1].0, 1);
    assert_ne!(launches[0].1.start, launches[1].1.start);
    assert_ne!(launches[0].1.dest, launches[1].1.dest);
    let restored = crate::replay::Replay::decode(&replay.encode().unwrap()).unwrap();
    let mut copy = Vec::new();
    let end = restored.run_with(|tick, w| {
        for shot in &w.tower_shots {
            copy.push((tick, *shot));
        }
    });
    assert_eq!(launches, copy);
    assert_eq!(snapshot::state_hash(&end), snapshot::state_hash(&w));

    let old = launches[0].1.building;
    w.demolish_building(old);
    let id = place(&mut w, "turtow", positions[0]);
    assert_eq!(id.index, old.index);
    assert_ne!(id.generation, old.generation);
    let cmd = Command::AttackPointBuildings {
        buildings: vec![old, id],
        point: V2::from_int(28, 28),
    };
    w.step(&[cmd]);
    assert_eq!(w.tower_shots.len(), 1);
    assert_eq!(w.tower_shots[0].building, id);
    assert!(w
        .projectiles
        .iter()
        .filter(|p| p.alive)
        .all(|p| p.generation > 0));
    let mut after = snapshot::load(&snapshot::save(&w).unwrap()).unwrap();
    assert_eq!(after.tower_shots, w.tower_shots);
    for _ in 0..60 {
        w.step(&[]);
        after.step(&[]);
        assert!(w.tower_shots.is_empty() && after.tower_shots.is_empty());
        assert_eq!(snapshot::state_hash(&w), snapshot::state_hash(&after));
    }
}

#[test]
fn tower_arc_and_short_fuse_use_the_physical_start_on_slopes() {
    let Some((world, _)) = supplied() else { return };
    for peak in [None, Some(22), Some(26)] {
        let mut w = world.clone();
        let id = place(&mut w, "eurtow", V2::from_int(20, 20));
        let base = w.building(id).unwrap().pos();
        let class = w.building(id).unwrap().class as usize;
        w.building_classes[class]
            .weapon
            .as_mut()
            .unwrap()
            .dispersion = Fx::ZERO;
        let point = base + V2::from_int(10, 10);
        if let Some(x) = peak {
            w.map.set_height(x, x, Fx::from_num(6));
        }
        w.step(&[Command::AttackPointBuildings {
            buildings: vec![id],
            point,
        }]);
        let pellet = &w.projectiles[0];
        let ball = &w.projectiles[2];
        assert_eq!(pellet.start, base + EURTOW[0].offset);
        assert_eq!(ball.start, pellet.start);
        assert_eq!(ball.start_y, Fx::lit("2.1"));
        assert_eq!(ball.dest_y, Fx::ZERO);
        let distance = (point - ball.start).len();
        let apex = w.weapons[W_NUCL2PTOW as usize].apex(distance);
        assert_eq!(
            ball.height_at(&w.weapons, Fx::ONE / 2),
            ball.start_y / 2 + apex
        );
        let burst = pellet.burst(&w.weapons);
        let mut copy = snapshot::load(&snapshot::save(&w).unwrap()).unwrap();
        let mut hits = Vec::new();
        for _ in 0..30 {
            w.step(&[]);
            copy.step(&[]);
            assert_eq!(w.projectile_impacts, copy.projectile_impacts);
            hits.extend(
                w.projectile_impacts
                    .iter()
                    .filter(|p| p.source.is_some())
                    .copied(),
            );
        }
        assert_eq!(snapshot::state_hash(&w), snapshot::state_hash(&copy));
        let hit = |weapon| hits.iter().find(|p| p.weapon == weapon).unwrap().at;
        if peak == Some(22) {
            assert!(hit(W_PUSSTRELA).x < burst.x);
        } else {
            assert_eq!(hit(W_PUSSTRELA), burst);
        }
        if let Some(x) = peak {
            assert!(hit(W_NUCL2PTOW).x < Fx::from_num(x));
        } else {
            assert_eq!(hit(W_NUCL2PTOW), point);
        }
    }
}

#[test]
fn target_box_changes_the_aim_before_the_sector_check() {
    let Some((mut w, _)) = supplied() else { return };
    let tower = place(&mut w, "eurtow", V2::from_int(20, 20));
    let base = w.building(tower).unwrap().pos();
    let class = w.building(tower).unwrap().class as usize;
    w.building_classes[class]
        .weapon
        .as_mut()
        .unwrap()
        .dispersion = Fx::ZERO;
    let barracks = classgen::building_index(&w.building_classes, "turbar").unwrap();
    let id = w
        .place_building_forced(1, barracks, base + V2::from_int(15, 0))
        .unwrap();
    let aim = w.building(id).unwrap().pos();
    assert!(!can_acquire("eurtow", aim - base));
    // turbar.prop:62–67,119. Центр (−.075, −.05) и крен 135°.
    // weapon.script:690–701. После поворота цель выходит из границы 0°.
    let axis = crate::rotate::dir_from_roll(135);
    let offset = axis.scale(Fx::from_num(-15) / 200)
        + V2::new(-axis.y, axis.x).scale(Fx::from_num(-10) / 200);
    let mut oracle = w.clone();
    let y = (Fx::from_num(180) / 100)
        * (Fx::lit("0.2") + projectile::random_unit(&mut oracle) * Fx::lit("0.4"));
    w.building_mut(tower).unwrap().chase = Some(Target::Building(id));
    w.step(&[]);
    assert_eq!(w.tower_shots[0].dest, aim + offset);
    assert_eq!(w.tower_shots[0].port, 6);
    assert_eq!(w.projectiles[2].dest_y, y);
    assert_eq!(w.projectiles[2].target, None);
    assert_eq!(w.projectiles[0].dest_y, y + Fx::lit("0.15"));
}

#[test]
fn ship_aim_rechecks_the_paid_tower_sector_at_the_tag() {
    let Some((mut world, _)) = supplied() else {
        return;
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/units.ron");
    if !path.exists() {
        eprintln!("ПРОПУСК: отсутствует extracted/units.ron");
        return;
    }
    let db = classgen::SpecDb::load(&path).unwrap();
    world.classes = classgen::build(&db);
    let ship = classgen::class_index(&world.classes, "frigate").unwrap();
    // building.inc/ontagstates.inc:383–414, objcustom.cfg:11042–11097,
    // 22893–22956,25718–25797,42467–42498. Исходный луч на +X.
    for (sid, positive, negative) in [
        ("porpor", &[0][..], &[3][..]),
        ("eurtow", &[6][..], &[5][..]),
        ("rustow", &[0][..], &[9][..]),
        ("turtow", &[0, 1][..], &[6, 7][..]),
    ] {
        for (dir, expected) in [
            (V2::from_int(1, 0), positive),
            (V2::from_int(-1, 0), negative),
            (V2::from_int(0, 1), &[][..]),
            (V2::from_int(0, -1), &[][..]),
        ] {
            let mut w = world.clone();
            let tower = place(&mut w, sid, V2::from_int(5, 20));
            let base = w.building(tower).unwrap().pos();
            let class = w.building(tower).unwrap().class as usize;
            let wp = w.building_classes[class].weapon.as_mut().unwrap();
            wp.dispersion = Fx::ZERO;
            let cost = wp.shot_cost;
            let victim = w.spawn(1, ship, base + V2::from_int(15, 0));
            w.unit_mut(victim).unwrap().search_enemy = false;
            w.unit_mut(victim).unwrap().facing = dir;
            w.building_mut(tower).unwrap().chase = Some(Target::Unit(victim));
            w.step(&[]);
            for resource in [RES_IRON as usize, RES_COAL as usize] {
                assert_eq!(
                    w.resources(0)[resource],
                    100 - cost[resource],
                    "{sid} {dir:?}"
                );
            }
            if expected.is_empty() {
                assert!(w.tower_shots.is_empty());
                assert_eq!(w.building(tower).unwrap().cooldown, 0);
                assert!(w.building(tower).unwrap().chase.is_none());
            } else {
                assert!(expected.contains(&w.tower_shots[0].port), "{sid} {dir:?}");
                assert_eq!(w.projectiles.len(), 3);
            }
        }
    }
}

#[test]
fn ship_target_uses_the_object_box_and_world_heading() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/units.ron");
    if !path.exists() {
        eprintln!("ПРОПУСК: отсутствует extracted/units.ron");
        return;
    }
    let db = classgen::SpecDb::load(&path).unwrap();
    let mut w = World::new(7, Map::open(64, 64), classgen::build(&db));
    w.map.set_height(20, 20, Fx::from_num(3));
    let aim = V2::from_int(20, 20);
    // weapon.script:682–706. Курс +X, −X, +Z, −Z. После расширения
    // unit.inc/initial.inc:46–55,239–248 только у xebec меняется центр.
    for (sid, offsets, height) in [
        ("frigate", [(0, 600), (0, -600), (-600, 0), (600, 0)], 50),
        ("galley", [(0, 500), (0, -500), (-500, 0), (500, 0)], 80),
        ("battleship", [(0, 250), (0, -250), (-250, 0), (250, 0)], 50),
        ("yacht", [(0, 25), (0, -25), (-25, 0), (25, 0)], 55),
        ("yachttur", [(0, 25), (0, -25), (-25, 0), (25, 0)], 25),
        ("chaika", [(0, 0); 4], 10),
        ("xebec", [(0, 0); 4], 100),
        ("ferry", [(0, 0); 4], 100),
        ("fishboat", [(0, 0); 4], 20),
    ] {
        let class = classgen::class_index(&w.classes, sid).unwrap();
        let id = w.spawn(1, class, aim);
        for (dir, (x, z)) in [(1, 0), (-1, 0), (0, 1), (0, -1)].into_iter().zip(offsets) {
            w.unit_mut(id).unwrap().facing = V2::from_int(dir.0, dir.1);
            let mut oracle = w.clone();
            let y = Fx::from_num(height) / 100
                * (Fx::lit("0.05") + projectile::random_unit(&mut oracle) * Fx::lit("0.075"));
            let (end, end_y) = super::super::shot_end(&mut w, Some(Target::Unit(id)), aim);
            let expected = aim + V2::new(Fx::from_num(x) / 1000, Fx::from_num(z) / 1000);
            assert_eq!(end, expected, "{sid} {dir:?}");
            assert_eq!(end_y, Fx::from_num(3) + y, "{sid}");
            assert_eq!(w.rng, oracle.rng);
        }
    }
}
