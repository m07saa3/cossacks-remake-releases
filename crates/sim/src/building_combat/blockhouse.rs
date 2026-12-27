//! Бойницы блокгауза (M4-packhouse-shot §§3,6). Мировые оси, без поворота
//! на крен здания. Номер точки совпадает с индексом в ShotPoints.

use super::shotpoints::{choose, contains};
use crate::terrain_fire;
use crate::{BuildingId, Fx, World, V2};
use serde::{Deserialize, Serialize};

/// Один состоявшийся выпуск. Для дыма и искр направление равно dest − start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockhouseShot {
    pub building: BuildingId,
    pub port: u8,
    pub start: V2,
    /// Абсолютная Y бойницы.
    pub height: Fx,
    /// Цель после разброса в плоскости XZ.
    pub dest: V2,
}

#[derive(Clone, Copy)]
struct Port {
    quadrant: u8,
    offset: V2,
    height: Fx,
}

const fn port(quadrant: u8, x: &str, y: &str, z: &str) -> Port {
    Port {
        quadrant,
        offset: V2 {
            x: Fx::lit(x),
            y: Fx::lit(z),
        },
        height: Fx::lit(y),
    }
}

// game/var/objcustom.cfg:26179–26389, ShotPoints в порядке файла.
#[rustfmt::skip]
const MISBLG: [Port; 26] = [
    port(1, "0.448712795972824", "1.39999973773956", "1.65648627281189"), // 26181
    port(1, "0.00706589128822088", "1.39999973773956", "1.24702835083008"), // 26189
    port(1, "-0.399504601955414", "1.39999973773956", "0.820392429828644"), // 26197
    port(1, "-0.820021986961365", "1.39999973773956", "0.407635033130646"), // 26205
    port(1, "-1.24408888816834", "1.39999973773956", "-0.00954706687480211"), // 26213
    port(1, "-1.66407573223114", "1.39999973773956", "-0.431450366973877"), // 26221
    port(2, "-1.66637969017029", "1.39999973773956", "-0.881658792495727"), // 26229
    port(2, "-1.27344274520874", "1.39999973773956", "-1.27984023094177"), // 26237
    port(2, "-0.875811278820038", "1.39999973773956", "-1.67729735374451"), // 26245
    port(3, "-0.435363262891769", "1.39999973773956", "-1.66379117965698"), // 26253
    port(3, "-0.0069700637832284", "1.39999973773956", "-1.26625287532806"), // 26261
    port(3, "0.399623781442642", "1.39999973773956", "-0.829661548137665"), // 26269
    port(3, "0.816243886947632", "1.39999973773956", "-0.404935121536255"), // 26277
    port(3, "1.2458370923996", "1.39999973773956", "0.00611272267997265"), // 26285
    port(3, "1.64754819869995", "1.39999973773956", "0.432684183120728"), // 26293
    port(0, "1.66180992126465", "1.39999973773956", "0.882483184337616"), // 26301
    port(0, "1.27274358272552", "1.39999973773956", "1.28197598457336"), // 26309
    port(0, "0.866412043571472", "1.39999973773956", "1.67316961288452"), // 26317
    port(1, "0.27786910533905", "0.600000023841858", "1.09913563728333"), // 26325
    port(1, "0.164773672819138", "0.600000023841858", "1.01044225692749"), // 26333
    port(1, "-0.99209189414978", "0.600000023841858", "-0.192394226789474"), // 26341
    port(1, "-1.11109745502472", "0.600000023841858", "-0.281509876251221"), // 26349
    port(1, "0.168561607599258", "2.14999914169312", "0.806478142738342"), // 26357
    port(1, "-0.769694805145264", "2.14999914169312", "-0.0828582048416138"), // 26365
    port(3, "-0.17247149348259", "2.14999914169312", "-0.805105209350586"), // 26373
    port(3, "0.749338626861572", "2.14999914169312", "0.115020915865898"), // 26381
];

// game/var/objcustom.cfg:26392–26602, ShotPoints в порядке файла.
#[rustfmt::skip]
const MISBLG2: [Port; 26] = [
    port(0, "1.64925575256348", "1.38324677944183", "-0.455178081989288"), // 26394
    port(0, "1.23764038085938", "1.38324677944183", "-0.0180224068462849"), // 26402
    port(0, "0.821563720703125", "1.38324677944183", "0.399684309959412"), // 26410
    port(0, "0.399875044822693", "1.38324677944183", "0.813328981399536"), // 26418
    port(0, "-0.0278659351170063", "1.38324677944183", "1.23711776733398"), // 26426
    port(0, "-0.433593034744263", "1.38324677944183", "1.64880657196045"), // 26434
    port(1, "-0.865584969520569", "1.38324677944183", "1.65313935279846"), // 26442
    port(1, "-1.27024400234222", "1.38324677944183", "1.25898623466492"), // 26450
    port(1, "-1.66487610340118", "1.38324677944183", "0.865254640579224"), // 26458
    port(2, "-1.65620851516724", "1.38324677944183", "0.444164752960205"), // 26466
    port(2, "-1.25115084648132", "1.38324677944183", "0.0172942504286766"), // 26474
    port(2, "-0.831125020980835", "1.38324677944183", "-0.403024911880493"), // 26482
    port(2, "-0.409506380558014", "1.38324677944183", "-0.820023596286774"), // 26490
    port(2, "0.0068253418430686", "1.38324677944183", "-1.24997663497925"), // 26498
    port(2, "0.44388610124588", "1.38324677944183", "-1.64371383190155"), // 26506
    port(3, "0.867233753204346", "1.38324677944183", "-1.64565682411194"), // 26514
    port(3, "1.26106333732605", "1.38324677944183", "-1.25128602981567"), // 26522
    port(3, "1.66485166549683", "1.38324677944183", "-0.851263999938965"), // 26530
    port(0, "1.08876800537109", "0.568349599838257", "-0.277362465858459"), // 26538
    port(0, "0.986422419548035", "0.568349599838257", "-0.193804264068604"), // 26546
    port(0, "-0.194078683853149", "0.568349599838257", "0.995203852653503"), // 26554
    port(0, "-0.290476500988007", "0.568349599838257", "1.09884774684906"), // 26562
    port(0, "0.815138816833496", "2.1675386428833", "-0.163979828357697"), // 26570
    port(0, "-0.104691252112389", "2.1675386428833", "0.750093221664429"), // 26578
    port(2, "-0.771348118782044", "2.1675386428833", "0.155485689640045"), // 26586
    port(2, "0.112602427601814", "2.1675386428833", "-0.748128414154053"), // 26594
];

fn ports(sid: &str) -> Option<&'static [Port]> {
    match sid {
        "misblg" => Some(&MISBLG),
        "misblg2" => Some(&MISBLG2),
        _ => None,
    }
}

/// misc.script:1500–1512,5963–6003, weapon.script:1086. Угол от +X к +Z.
/// VectorCross (FUN_004a2a60:106454) даёт Y = −Δz для вектора от цели к стрелку.
/// Открытые окна
/// 5…85, 95…175, 185…265, 275…355 (objcustom.cfg:26181–26601).
/// Сравнение без деления и округления произведений на границе.
fn sector(delta: V2) -> Option<u8> {
    let q = match (delta.x > Fx::ZERO, delta.y > Fx::ZERO) {
        (true, true) => 0,
        (false, true) => 1,
        (false, false) => 2,
        (true, false) => 3,
    };
    let angle = i32::from(q) * 90;
    contains([Fx::from_num(angle + 5), Fx::from_num(angle + 85)], delta).then_some(q)
}

/// Биты в порядке файла. На поиске и при выстреле проверяется путь
/// от реальной бойницы до точки прямого урона (M4-ridge-fire §4.1).
fn available(w: &World, ports: &[Port], from: V2, aim: V2, point: bool, quadrant: u8) -> u32 {
    let base = w.map.surface_height_at(from);
    let mut mask = 0;
    for (i, p) in ports.iter().enumerate() {
        if p.quadrant == quadrant
            && !terrain_fire::blocked(&w.map, from + p.offset, base + p.height, aim, point)
        {
            mask |= 1 << i;
        }
    }
    mask
}

/// На этапе поиска исключаем закрытых врагов. Отказ сектора у уже выданного
/// приказа происходит позже, на теге атаки (ontagstates.inc:401–414).
pub(super) fn can_acquire(w: &World, sid: &str, from: V2, aim: V2) -> bool {
    let Some(ports) = ports(sid) else {
        return !terrain_fire::blocked(
            &w.map,
            from,
            w.map.surface_height_at(from) + Fx::ONE / 2,
            aim,
            false,
        );
    };
    sector(aim - from).is_some_and(|q| available(w, ports, from, aim, false, q) != 0)
}

#[derive(Clone, Copy)]
pub(super) enum Shot {
    Ordinary,
    Blocked,
    OutsideSector,
    Ports(u32),
}

pub(super) fn prepare(w: &World, building: BuildingId, aim: V2, point: bool) -> Shot {
    let b = &w.buildings[building.index as usize];
    let from = b.pos();
    let ports = ports(&w.building_classes[b.class as usize].sid);
    let Some((ports, q)) = ports.zip(sector(aim - from)) else {
        if terrain_fire::blocked(
            &w.map,
            from,
            w.map.surface_height_at(from) + Fx::ONE / 2,
            aim,
            point,
        ) {
            return Shot::Blocked;
        }
        return if ports.is_some() {
            Shot::OutsideSector
        } else {
            Shot::Ordinary
        };
    };
    let mask = available(w, ports, from, aim, point, q);
    if mask == 0 {
        return Shot::Blocked;
    }
    Shot::Ports(mask)
}

/// ontagstates.inc:391–398,420–449. После прямого урона (либо по точке
/// без урона) создаём один носитель без цели.
pub(super) fn emit(
    w: &mut World,
    building: BuildingId,
    aim: V2,
    point: bool,
    dispersion: Fx,
    mut mask: u32,
) {
    let b = &w.buildings[building.index as usize];
    let from = b.pos();
    let ports = ports(&w.building_classes[b.class as usize].sid).unwrap();
    let q = ports[mask.trailing_zeros() as usize].quadrant;
    // weapon.script:625–646,1039–1155. Если разброс попал в разрыв,
    // сохраняем исходный список (M4-packhouse-shot §6).
    let dest = crate::projectile::apply_dispersion(w, from, aim, dispersion);
    if let Some(other) = sector(dest - from).filter(|&other| other != q) {
        let adjusted = available(w, ports, from, aim, point, other);
        if adjusted != 0 {
            mask = adjusted;
        }
    }
    let index = choose(mask, crate::projectile::random_unit(w));
    let p = ports[index];
    w.blockhouse_shots.push(BlockhouseShot {
        building,
        port: index as u8,
        start: from + p.offset,
        height: w.map.surface_height_at(from) + p.height,
        dest,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classgen::{self, BuildingDb};
    use crate::economy::{RES_COAL, RES_IRON};
    use crate::scenario::{m1_classes, CLASS_MUSKETEER};
    use crate::weapon::W_SHOTBLOCKHOUSE;
    use crate::{snapshot, Map, Target, UnitId};

    fn world() -> Option<World> {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/buildings.ron");
        if !path.exists() {
            eprintln!("ПРОПУСК: отсутствует extracted/buildings.ron");
            return None;
        }
        let db = BuildingDb::load(&path).unwrap();
        let mut classes = m1_classes();
        classes[CLASS_MUSKETEER as usize].maxhp = 1000;
        let mut w = World::new(7, Map::open(64, 64), classes)
            .with_building_classes(classgen::build_buildings(&db));
        w.set_resources(0, [100; crate::NUM_RESOURCES]);
        Some(w)
    }

    fn place(w: &mut World, sid: &str, pos: V2) -> BuildingId {
        let class = classgen::building_index_for(&w.building_classes, 12, sid).unwrap();
        w.place_building_forced(0, class, pos).unwrap()
    }

    fn victim(w: &mut World, pos: V2) -> UnitId {
        let id = w.spawn(1, CLASS_MUSKETEER, pos);
        w.unit_mut(id).unwrap().search_enemy = false;
        id
    }

    #[test]
    fn port_table_and_open_angles() {
        for (ports, counts, heights) in [
            (
                MISBLG,
                [3, 12, 3, 8],
                ["1.39999973773956", "0.600000023841858", "2.14999914169312"],
            ),
            (
                MISBLG2,
                [12, 3, 8, 3],
                ["1.38324677944183", "0.568349599838257", "2.1675386428833"],
            ),
        ] {
            for (q, count) in counts.into_iter().enumerate() {
                let indices: Vec<_> = ports
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.quadrant as usize == q)
                    .map(|(i, _)| i)
                    .collect();
                assert_eq!(indices.len(), count);
                let mask = indices.iter().fold(0, |m, i| m | (1 << i));
                assert_eq!(choose(mask, Fx::ZERO), indices[0]);
                assert_eq!(choose(mask, Fx::ONE - Fx::DELTA), indices[count - 1]);
                let dir = |angle| crate::rotate::rotate_y(Fx::ONE, -Fx::from_num(angle));
                let angle = q as i32 * 90;
                for gap in [0, 4, 5, 85, 86, 89] {
                    assert_eq!(sector(dir(angle + gap)), None);
                }
                for inner in [6, 45, 84] {
                    assert_eq!(sector(dir(angle + inner)), Some(q as u8));
                }
            }
            for (p, layer) in ports
                .iter()
                .zip([0; 18].into_iter().chain([1; 4]).chain([2; 4]))
            {
                assert_eq!(p.height, Fx::lit(heights[layer]));
            }
        }
        assert_eq!(sector(V2::ZERO), None);
        assert_eq!(sector(V2::from_int(1, 1)), Some(0));
        assert_eq!(sector(V2::from_int(1, -1)), Some(3));
    }

    #[test]
    fn supplied_blockhouses_pay_once_and_shoot_from_their_own_ports() {
        for sid in ["misblg", "misblg2"] {
            let Some(mut w) = world() else { return };
            let building = place(&mut w, sid, V2::from_int(20, 20));
            let b = w.building(building).unwrap();
            let from = b.pos();
            let bc = &w.building_classes[b.class as usize];
            let wp = bc.weapon.as_ref().unwrap();
            assert_eq!(wp.weapon_type, W_SHOTBLOCKHOUSE);
            assert_eq!(wp.damage, 85);
            assert_eq!(wp.pause_ticks, 1);
            assert_eq!(wp.detect_min, Fx::lit("10.3125"));
            assert_eq!(wp.range_max, Fx::lit("17.8125"));
            assert_eq!(bc.search_radius, Fx::lit("18.75"));
            let diagonal = crate::fx::fx_sqrt(Fx::from_num(72));
            let aim = from + V2::new(diagonal, diagonal);
            let target = victim(&mut w, aim);
            w.step(&[]);
            assert_eq!(
                w.building(building).unwrap().chase,
                Some(Target::Unit(target))
            );
            assert_eq!(w.building(building).unwrap().cooldown, 1);
            assert_eq!(w.resources(0)[RES_IRON as usize], 98);
            assert_eq!(w.resources(0)[RES_COAL as usize], 98);
            assert_eq!(w.unit(target).unwrap().hp, 915);
            let [event] = w.blockhouse_shots.as_slice() else {
                panic!("{sid}: нет выпуска")
            };
            let port = ports(sid).unwrap()[event.port as usize];
            assert_eq!(port.quadrant, 0);
            if sid == "misblg" {
                assert!((15..=17).contains(&event.port));
            } else {
                assert!(event.port < 6 || (18..=23).contains(&event.port));
            }
            assert_eq!(event.start, from + port.offset);
            assert_eq!(event.height, port.height);
            assert_eq!(event.dest, aim);
            assert_eq!(event.building, building);
            assert!(w.projectile_impacts.is_empty());
            assert!(w.projectiles.is_empty());
            let mut restored = snapshot::load(&snapshot::save(&w).unwrap()).unwrap();
            assert_eq!(restored.blockhouse_shots, w.blockhouse_shots);
            let hash = snapshot::state_hash(&restored);
            restored.blockhouse_shots.clear();
            assert_ne!(snapshot::state_hash(&restored), hash);
            w.building_mut(building).unwrap().search_enemy = false;
            w.step(&[]);
            assert!(w.blockhouse_shots.is_empty());
        }
    }

    #[test]
    fn sector_rejection_costs_ammo_but_ridge_rejection_does_not() {
        let Some(mut w) = world() else { return };
        let building = place(&mut w, "misblg", V2::from_int(20, 20));
        let from = w.building(building).unwrap().pos();
        let target = victim(&mut w, from + V2::from_int(12, 0));
        w.step(&[]);
        assert_eq!(w.resources(0)[RES_IRON as usize], 100);
        assert_eq!(w.building(building).unwrap().chase, None);
        w.building_mut(building).unwrap().chase = Some(Target::Unit(target));
        w.step(&[]);
        assert_eq!(w.resources(0)[RES_IRON as usize], 98);
        assert_eq!(w.building(building).unwrap().cooldown, 0);
        assert_eq!(w.building(building).unwrap().chase, None);
        assert!(w.blockhouse_shots.is_empty());
        assert_eq!(w.unit(target).unwrap().hp, 1000);
        let aim = from + V2::from_int(8, -8);
        for x in 24..=25 {
            w.map.set_height(x, 16, Fx::from_num(3));
            w.map.set_height(x, 17, Fx::from_num(3));
        }
        w.building_mut(building).unwrap().attack_point = Some(aim);
        w.step(&[]);
        assert_eq!(w.resources(0)[RES_IRON as usize], 98);
        assert_eq!(w.building(building).unwrap().cooldown, 20);
        assert_eq!(w.building(building).unwrap().attack_point, None);
        assert!(w.blockhouse_shots.is_empty());
    }

    #[test]
    fn both_blockhouses_reject_every_gap_before_acquisition_and_on_the_tag() {
        let Some(world) = world() else { return };
        for sid in ["misblg", "misblg2"] {
            for quadrant in 0..4 {
                for angle in [0, 5, 85, 90] {
                    let mut w = world.clone();
                    let id = place(&mut w, sid, V2::from_int(20, 20));
                    let base = w.building(id).unwrap().pos();
                    let dir =
                        crate::rotate::rotate_y(Fx::ONE, -Fx::from_num(quadrant * 90 + angle));
                    let aim = base + dir.scale(Fx::from_num(12));
                    let victim = victim(&mut w, aim);
                    w.step(&[]);
                    assert_eq!(w.building(id).unwrap().chase, None);
                    assert_eq!(w.resources(0)[RES_IRON as usize], 100);
                    w.building_mut(id).unwrap().chase = Some(Target::Unit(victim));
                    w.step(&[]);
                    assert_eq!(w.building(id).unwrap().chase, None);
                    assert_eq!(w.building(id).unwrap().cooldown, 0);
                    assert_eq!(w.resources(0)[RES_IRON as usize], 98);
                    assert_eq!(w.resources(0)[RES_COAL as usize], 98);
                    assert_eq!(w.unit(victim).unwrap().hp, 1000);
                    assert!(w.blockhouse_shots.is_empty());
                    assert!(w.projectile_impacts.is_empty());
                }
            }
        }
    }

    #[test]
    fn every_blockhouse_port_can_fire_from_its_own_xyz() {
        let Some(world) = world() else { return };
        for sid in ["misblg", "misblg2"] {
            let mut w = world.clone();
            let id = place(&mut w, sid, V2::from_int(20, 20));
            let base = w.building(id).unwrap().pos();
            let ports = ports(sid).unwrap();
            let mut seen = 0u32;
            for quadrant in 0..4 {
                let mut scene = w.clone();
                let angle = quadrant * 90 + 45;
                let aim = base + crate::rotate::rotate_y(Fx::from_num(12), -Fx::from_num(angle));
                victim(&mut scene, aim);
                let mask = available(&scene, ports, base, aim, false, quadrant as u8);
                for seed in 1..=256 {
                    let mut trial = scene.clone();
                    trial.rng = crate::rng::Rng::new(seed);
                    trial.step(&[]);
                    let [shot] = trial.blockhouse_shots.as_slice() else {
                        panic!("{sid} {quadrant}")
                    };
                    let port = &ports[shot.port as usize];
                    assert_eq!(port.quadrant, quadrant as u8);
                    assert_eq!(shot.start, base + port.offset);
                    assert_eq!(shot.height, port.height);
                    assert_eq!(shot.dest, aim);
                    seen |= 1 << shot.port;
                    if seen & mask == mask {
                        break;
                    }
                }
            }
            assert_eq!(seen, (1 << ports.len()) - 1, "{sid}");
        }
    }

    #[test]
    fn point_carriers_have_separate_origins_and_no_damage() {
        let Some(mut w) = world() else { return };
        let a = place(&mut w, "misblg", V2::from_int(20, 20));
        let b = place(&mut w, "misblg2", V2::from_int(36, 20));
        let aim = w.building(a).unwrap().pos() + V2::from_int(8, -8);
        let target = victim(&mut w, aim);
        for id in [a, b] {
            w.building_mut(id).unwrap().attack_point = Some(aim);
        }
        w.step(&[]);
        assert_eq!(w.unit(target).unwrap().hp, 1000);
        let [first, second] = w.blockhouse_shots.as_slice() else {
            panic!("ожидались два выпуска")
        };
        assert_eq!((first.building, second.building), (a, b));
        assert_ne!(first.start, second.start);
        assert_eq!(first.dest, second.dest);
        assert!(w.projectile_impacts.is_empty());
        assert_eq!(w.resources(0)[RES_COAL as usize], 96);
    }

    #[test]
    fn blocked_target_does_not_hide_an_open_one() {
        let Some(mut w) = world() else { return };
        let b = place(&mut w, "misblg2", V2::from_int(20, 20));
        let from = w.building(b).unwrap().pos();
        let hidden = victim(&mut w, from + V2::from_int(8, -8));
        let open = victim(&mut w, from + V2::from_int(-9, -9));
        for x in 24..=25 {
            w.map.set_height(x, 16, Fx::from_num(3));
            w.map.set_height(x, 17, Fx::from_num(3));
        }
        w.step(&[]);
        assert_eq!(w.building(b).unwrap().chase, Some(Target::Unit(open)));
        assert_eq!(w.unit(hidden).unwrap().hp, 1000);
        assert_eq!(w.unit(open).unwrap().hp, 915);
    }

    #[test]
    fn a_single_peak_can_close_some_ports_without_masking_a_clear_one() {
        let Some(mut w) = world() else { return };
        let b = place(&mut w, "misblg2", V2::from_int(20, 20));
        let from = w.building(b).unwrap().pos();
        let aim = from + V2::from_int(8, 8);
        w.map.set_height(24, 24, Fx::from_num(3));
        let mask = available(&w, &MISBLG2, from, aim, false, 0);
        assert!((1..12).contains(&mask.count_ones()));
        victim(&mut w, aim);
        w.step(&[]);
        assert_eq!(w.blockhouse_shots.len(), 1);
        assert_ne!(mask & (1 << w.blockhouse_shots[0].port), 0);
    }

    #[test]
    fn both_detection_and_firing_window_must_accept_the_shot() {
        let Some(mut w) = world() else { return };
        let b = place(&mut w, "misblg", V2::from_int(20, 20));
        let from = w.building(b).unwrap().pos();
        for d in [
            Fx::lit("7.5"),
            Fx::lit("10.3125"),
            Fx::lit("17.8125"),
            Fx::lit("18.75"),
        ] {
            // Треугольник 3:4:5 даёт точные концы обоих окон в Q32.32.
            let delta = V2::new(d * 3 / 5, -d * 4 / 5);
            assert_eq!(delta.len(), d);
            w.building_mut(b).unwrap().attack_point = Some(from + delta);
            w.step(&[]);
            let expected = (Fx::lit("10.3125")..=Fx::lit("17.8125")).contains(&d);
            assert_eq!(!w.blockhouse_shots.is_empty(), expected, "{d}");
        }
    }

    #[test]
    fn no_ammo_no_search_or_wrong_material_never_emits() {
        let Some(mut w) = world() else { return };
        let b = place(&mut w, "misblg", V2::from_int(20, 20));
        let from = w.building(b).unwrap().pos();
        let target = victim(&mut w, from + V2::from_int(8, -8));
        let mut resources = w.resources(0);
        resources[RES_COAL as usize] = 1;
        w.set_resources(0, resources);
        w.step(&[]);
        assert_eq!(w.resources(0), resources);
        assert_eq!(w.building(b).unwrap().chase, Some(Target::Unit(target)));
        assert!(w.blockhouse_shots.is_empty());
        w.set_resources(0, [100; crate::NUM_RESOURCES]);
        w.building_mut(b).unwrap().search_enemy = false;
        w.step(&[]);
        assert!(w.blockhouse_shots.is_empty());
        w.building_mut(b).unwrap().search_enemy = true;
        w.kill(target);
        w.step(&[]);
        assert!(w.blockhouse_shots.is_empty());
        let class = classgen::building_index(&w.building_classes, "eursto").unwrap();
        let store = w
            .place_building_forced(1, class, from + V2::from_int(8, -8))
            .unwrap();
        w.building_mut(b).unwrap().chase = Some(Target::Building(store));
        w.step(&[]);
        assert!(w.blockhouse_shots.is_empty());
        assert_eq!(w.resources(0)[RES_COAL as usize], 100);
    }
}
