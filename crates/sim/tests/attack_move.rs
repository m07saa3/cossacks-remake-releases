//! M4-attack-move §7. Плоская карта, готовое оружие, без улучшений.

use sim::classgen::{self, SpecDb};
use sim::scenario::{self, CLASS_DRUMMER, CLASS_MUSKETEER, CLASS_OFFICER, CLASS_PIKEMAN};
use sim::{orders, snapshot, Command, Fx, Map, Order, OrderRequest, UnitId, World, V2};

fn at(x: i32) -> V2 {
    V2::from_int(x, 32)
}

fn march(units: Vec<UnitId>) -> Command {
    Command::Move {
        units,
        goal: at(64),
        attack: true,
        dir: V2::from_int(1, 0),
    }
}

fn shoot(unit: UnitId, target: UnitId) -> Command {
    Command::Attack {
        units: vec![unit],
        target: target.into(),
    }
}

fn world() -> World {
    let mut w = World::new(13, Map::open(128, 128), scenario::m1_classes());
    w.set_resources(0, [10_000; sim::NUM_RESOURCES]);
    w
}

fn shooter(w: &mut World, class: u16, u: Fx, stand: u8) -> UnitId {
    let id = w.spawn(0, class, at(32));
    let s = &mut w.units[id.index as usize];
    s.uniqrnd = u;
    s.stand_ticks = stand;
    s.search_timer = 0;
    s.facing = V2::from_int(1, 0);
    s.weapon_ready = true;
    id
}

fn victim(w: &mut World, class: u16, x: i32) -> UnitId {
    let id = w.spawn(1, class, at(x));
    w.units[id.index as usize].search_enemy = false;
    id
}

fn pike(w: &mut World, x: i32) -> UnitId {
    victim(w, CLASS_PIKEMAN, x)
}

fn auto(id: UnitId) -> Order {
    Order::Attack {
        target: id.into(),
        lock: false,
    }
}

#[test]
fn search_and_fire_have_distinct_edges_at_five_ticks() {
    for stand in [0, 5, 6] {
        let mut w = world();
        let s = shooter(&mut w, CLASS_MUSKETEER, Fx::ONE / 2, stand);
        let p = pike(&mut w, 46);
        let mut locked = w.clone();
        w.step(&[march(vec![s])]);
        let unit = w.unit(s).unwrap();
        assert_eq!(unit.chase, (stand > 5).then_some(p.into()));
        assert_eq!(unit.walking, stand <= 5);
        locked.step(&[shoot(s, p)]);
        let unit = locked.unit(s).unwrap();
        assert!(matches!(unit.order, Order::Attack { lock: true, .. }));
        assert_eq!(unit.walking, stand == 0);
        assert_eq!(unit.strike_seq, u16::from(stand != 0));
        if stand == 0 {
            while locked.unit(s).unwrap().strike_seq == 0 {
                assert!(locked.tick < 32);
                locked.step(&[]);
            }
            let unit = locked.unit(s).unwrap();
            assert!((unit.pos - at(46)).len() <= Fx::from_num(27) / 2);
            assert_eq!(unit.cooldown, 94);
        }
    }
    // U:5150–5156,8033–8034. Равенство исключает поиск, разрешает огонь.
    let mut w = world();
    let s = shooter(&mut w, CLASS_MUSKETEER, Fx::ONE / 2, 0);
    let p = pike(&mut w, 46);
    w.units[p.index as usize].pos.x -= Fx::ONE / 2;
    let mut locked = w.clone();
    w.step(&[march(vec![s])]);
    assert_eq!(w.unit(s).unwrap().chase, None);
    locked.step(&[shoot(s, p)]);
    assert_eq!(locked.unit(s).unwrap().strike_seq, 1);
    assert!(!locked.unit(s).unwrap().walking);
}

#[test]
fn retarget_breaks_equal_distance_ties_by_unit_index() {
    let mut w = world();
    let s = shooter(&mut w, CLASS_MUSKETEER, Fx::ONE / 4, 6);
    let first = pike(&mut w, 42);
    w.units[first.index as usize].hp = 1;
    // Кольцо сначала обходит верхний тайл, затем нижний.
    let lower_index = pike(&mut w, 42);
    w.units[lower_index.index as usize].pos.y += Fx::ONE;
    let higher_index = pike(&mut w, 42);
    w.units[higher_index.index as usize].pos.y -= Fx::ONE;

    w.step(&[shoot(s, first)]);
    assert!(w.unit(first).is_none());
    assert_eq!(w.unit(s).unwrap().order, auto(lower_index));
}

#[test]
fn a_kill_retargets_before_the_next_step_and_keeps_the_march() {
    for (lock, next, retarget) in [(false, 44, true), (false, 46, false), (true, 46, true)] {
        let mut w = world();
        let s = shooter(&mut w, CLASS_MUSKETEER, Fx::ONE / 4, 6);
        let first = pike(&mut w, 42);
        let second = pike(&mut w, next);
        w.units[first.index as usize].hp = 1;
        let orders = if lock {
            vec![
                shoot(s, first),
                Command::Enqueue {
                    units: vec![s],
                    order: OrderRequest::Move {
                        goal: at(64),
                        attack: true,
                        dir: V2::from_int(1, 0),
                    },
                },
            ]
        } else {
            vec![march(vec![s])]
        };
        w.step(&orders);
        assert!(w.unit(first).is_none());
        let unit = w.unit(s).unwrap();
        assert_eq!(unit.pos, at(32));
        assert_eq!(unit.search_timer, 7);
        assert_eq!(unit.chase, None);
        assert_eq!(unit.strike_seq, 1);
        assert_eq!(unit.cooldown, 94);
        assert!(matches!(
            orders::slot(unit, usize::from(retarget)),
            Order::Move { attack: true, .. }
        ));
        if retarget {
            assert_eq!(unit.order, auto(second));
        }
        let mut restored = snapshot::load(&snapshot::save(&w).unwrap()).unwrap();
        w.step(&[]);
        restored.step(&[]);
        assert_eq!(snapshot::state_hash(&w), snapshot::state_hash(&restored));
        let unit = w.unit(s).unwrap();
        assert_eq!(unit.chase, retarget.then_some(second.into()));
        assert_eq!(unit.pos == at(32), retarget);
        assert_eq!(unit.cooldown, 93);
        assert_eq!(unit.strike_seq, 1);
    }
}

#[test]
fn a_near_threat_only_adds_a_retreat_and_a_far_target_takes_precedence() {
    for (stand, difficulty, retreat) in [(0, 1, true), (26, 1, true), (26, 2, false), (27, 2, true)]
    {
        let mut w = world();
        w.set_difficulty(difficulty);
        let s = shooter(&mut w, CLASS_MUSKETEER, Fx::ONE / 4, stand);
        pike(&mut w, 36);
        let mut with_far = w.clone();
        let far = pike(&mut with_far, 42);
        with_far.step(&[march(vec![s])]);
        assert_eq!(with_far.unit(s).unwrap().order, auto(far));
        w.step(&[march(vec![s])]);
        let unit = w.unit(s).unwrap();
        assert_eq!(unit.chase, None);
        assert_eq!(unit.queue.len(), usize::from(retreat));
        assert!(matches!(
            orders::slot(unit, usize::from(retreat)),
            Order::Move { attack: true, .. }
        ));
        if retreat {
            assert!(matches!(unit.order, Order::Move { runaway: true, goal, .. }
                if goal == at(32) - V2::new(Fx::from_num(7) / 2, Fx::ZERO)));
            let _ = pike(&mut w, 42);
            for _ in 0..20 {
                w.step(&[]);
                assert_eq!(w.unit(s).unwrap().chase, None);
                assert_eq!(w.unit(s).unwrap().queue.len(), 1);
            }
        }
        let mut locked = world();
        let s = shooter(&mut locked, CLASS_MUSKETEER, Fx::ONE / 4, stand);
        let p = pike(&mut locked, 36);
        locked.step(&[shoot(s, p)]);
        let unit = locked.unit(s).unwrap();
        assert_eq!(
            matches!(unit.order, Order::Move { runaway: true, .. }),
            stand != 26
        );
    }
}

#[test]
fn a_hit_inserts_attack_before_retreat_during_march() {
    let mut w = world();
    let s = shooter(&mut w, CLASS_MUSKETEER, Fx::ONE / 4, 0);
    let p = w.spawn(1, CLASS_PIKEMAN, at(33));
    w.units[s.index as usize].search_timer = 7;
    w.units[p.index as usize].facing = V2::from_int(-1, 0);
    w.units[p.index as usize].weapon_ready = true;
    w.step(&[march(vec![s]), shoot(p, s)]);
    assert_eq!(w.unit(s).unwrap().order, auto(p));
    w.step(&[]);
    let unit = w.unit(s).unwrap();
    assert!(matches!(unit.order, Order::Move { runaway: true, .. }));
    assert_eq!(unit.queue[0], auto(p));
    assert!(matches!(unit.queue[1], Order::Move { attack: true, .. }));
}

#[test]
fn one_candidate_per_cell_and_a_stable_sto() {
    for start in [0, 1] {
        let mut w = world();
        let s = shooter(&mut w, CLASS_MUSKETEER, Fx::ONE / 4, 0);
        let a = pike(&mut w, 41);
        let b = pike(&mut w, 43);
        let seed = (0..100)
            .find(|&seed| (sim::rng::Rng::new(seed).next_u64() >> 63) == start)
            .unwrap();
        w.rng = sim::rng::Rng::new(seed);
        w.units[s.index as usize].cooldown = 90;
        let mut expected = w.rng.clone();
        expected.next_u64();
        let mut separate = w.clone();
        separate.units[b.index as usize].pos = at(44);
        w.step(&[march(vec![s])]);
        assert_eq!(w.rng, expected);
        let selected = if start == 0 { a } else { b };
        assert_eq!(w.unit(s).unwrap().order, auto(selected));
        let _ = pike(&mut w, 40);
        for _ in 0..10 {
            w.step(&[]);
        }
        assert_eq!(w.unit(s).unwrap().order, auto(selected));
        separate.step(&[march(vec![s])]);
        assert_eq!(separate.unit(s).unwrap().order, auto(a));
    }
}

#[test]
fn material_and_weapon_eligibility_precede_the_ring() {
    let mut w = world();
    let s = shooter(&mut w, CLASS_MUSKETEER, Fx::ONE / 4, 0);
    let wrong = pike(&mut w, 41);
    let mut iron = w.class_of(w.unit(wrong).unwrap()).clone();
    iron.material = sim::class::MATERIAL_IRON;
    w.classes.push(iron);
    w.units[wrong.index as usize].class = (w.classes.len() - 1) as u16;
    let right = pike(&mut w, 43);
    w.step(&[march(vec![s])]);
    assert_eq!(w.unit(s).unwrap().order, auto(right));
}

#[test]
fn a_cell_does_not_retry_after_a_candidate_outside_the_ring() {
    let mut w = world();
    let s = shooter(&mut w, CLASS_MUSKETEER, Fx::ONE / 2, 0);
    pike(&mut w, 46);
    pike(&mut w, 45);
    let seed = (0..100)
        .find(|&seed| sim::rng::Rng::new(seed).next_u64() >> 63 == 0)
        .unwrap();
    w.rng = sim::rng::Rng::new(seed);
    let mut expected = w.rng.clone();
    // Ячейка x=11 есть только во внешнем окне, внутреннее кончается на x=10.
    expected.next_u64();
    w.step(&[march(vec![s])]);
    assert_eq!(w.rng, expected);
    assert!(matches!(
        w.unit(s).unwrap().order,
        Order::Move { attack: true, .. }
    ));
}

#[test]
fn holding_ground_forbids_retreat_and_idle_extends_only_fire() {
    let mut w = world();
    let s = shooter(&mut w, CLASS_MUSKETEER, Fx::ONE / 2, 5);
    let p = pike(&mut w, 36);
    w.units[s.index as usize].stand_ground = true;
    w.step(&[]);
    assert_eq!(w.unit(s).unwrap().order, Order::Idle);
    assert_eq!(w.unit(s).unwrap().pos, at(32));
    w.units[p.index as usize].pos = at(47) + V2::new(Fx::ONE / 2, Fx::ZERO);
    w.units[s.index as usize].search_timer = 0;
    w.step(&[]);
    assert_eq!(w.unit(s).unwrap().chase, None);
    w.step(&[shoot(s, p)]);
    assert_eq!(w.unit(s).unwrap().strike_seq, 1);
    assert!(!w.unit(s).unwrap().walking);
}

#[test]
fn retreat_ends_without_a_turn_and_restores_the_original_march() {
    let mut w = world();
    let s = shooter(&mut w, CLASS_MUSKETEER, Fx::ONE / 4, 0);
    let p = pike(&mut w, 36);
    w.step(&[march(vec![s])]);
    let march = w.unit(s).unwrap().queue[0];
    w.kill(p);
    for _ in 0..70 {
        if w.unit(s).unwrap().order == march {
            break;
        }
        w.step(&[]);
    }
    let u = w.unit(s).unwrap();
    assert_eq!(u.order, march);
    assert_eq!(u.pos.x, Fx::from_num(57) / 2);
    assert_eq!(u.chase, None);
    assert!(u.queue.is_empty());
    w.step(&[]);
    assert!(w.unit(s).unwrap().pos.x > Fx::from_num(57) / 2);
}

#[test]
fn full_search_height_bonus_depends_on_the_lower_radius() {
    // unit.script:5462–5474. У musketeer18 R = 16,875, m = 21/32.
    // На высоте 1 цель в 18 тайлах попадает в кольцо только при m > 3,5.
    let mut base = world();
    base.map.set_height(32, 32, Fx::ONE);
    let class = &mut base.classes[CLASS_MUSKETEER as usize];
    class.weapon.as_mut().unwrap().detect = Fx::from_num(135) / 8;
    for (min, x, expect_attack) in [
        (Fx::from_num(21) / 32, 50, false),
        (Fx::from_num(21) / 32, 48, true),
        (Fx::from_num(7) / 2, 50, false),
        (Fx::from_num(7) / 2 + Fx::DELTA, 50, true),
    ] {
        let mut w = base.clone();
        w.classes[CLASS_MUSKETEER as usize].search_min = Some(min);
        let s = shooter(&mut w, CLASS_MUSKETEER, Fx::ZERO, 0);
        let p = pike(&mut w, x);
        w.step(&[march(vec![s])]);
        let u = w.unit(s).unwrap();
        assert_eq!(u.chase, expect_attack.then_some(p.into()), "m={min}, x={x}");
        assert_eq!(u.order == auto(p), expect_attack);
    }
}

#[test]
fn squad_alert_lasts_until_an_empty_fallback_search() {
    // miscext.script:7–53, unit.script:7141–7170. Только один боец
    // ищет цель, чтобы следующий поиск не начался в тот же тик.
    for class in [CLASS_PIKEMAN, CLASS_MUSKETEER] {
        let mut w = world();
        let s = shooter(&mut w, class, Fx::ZERO, 0);
        let mut soldiers = vec![s];
        for j in 1..15 {
            soldiers.push(w.spawn(0, class, V2::from_int(32, 32 + j)));
        }
        let officer = w.spawn(0, CLASS_OFFICER, at(30));
        let drummer = w.spawn(0, CLASS_DRUMMER, at(28));
        w.step(&[Command::FormSquad {
            officer,
            drummer,
            soldiers,
            kind: sim::formation::FormationKind::Line,
        }]);
        let members: Vec<_> = w.squads[0].members(&w).collect();
        for id in &members {
            w.units[id.index as usize].search_enemy = *id == s;
        }
        let p = pike(&mut w, if class == CLASS_MUSKETEER { 42 } else { 33 });
        w.units[s.index as usize].search_timer = 0;
        w.step(&[march(members.clone())]);
        assert!(w.squads[0].moving && w.squads[0].aggressive);
        assert_eq!(w.unit(s).unwrap().chase, None);
        w.units[p.index as usize].pos = at(90);
        for _ in 0..5 {
            w.step(&[]);
            assert!(w.squads[0].aggressive, "class={class}");
        }
        let mut with_ally = w.clone();
        let ally = members
            .into_iter()
            .find(|id| *id != s && w.unit(*id).unwrap().class == class)
            .unwrap();
        if class == CLASS_MUSKETEER {
            let mut behind_ridge = w.clone();
            behind_ridge.units[ally.index as usize].pos = at(81);
            for z in 30..=34 {
                behind_ridge.map.set_height(64, z, Fx::from_num(4));
            }
            behind_ridge.step(&[shoot(ally, p)]);
            assert_eq!(behind_ridge.unit(ally).unwrap().chase, Some(p.into()));
            assert_eq!(behind_ridge.unit(s).unwrap().chase, None);
            assert!(behind_ridge.squads[0].aggressive);
        }
        with_ally.step(&[shoot(ally, p)]);
        assert!(with_ally.squads[0].aggressive);
        assert_eq!(with_ally.unit(s).unwrap().chase, Some(p.into()));
        w.step(&[]);
        assert!(w.squads[0].moving);
        assert!(!w.squads[0].aggressive, "class={class}");
        assert_eq!(w.unit(s).unwrap().chase, None);
    }
}

#[test]
fn real_muskets_and_horses_use_their_own_weapon_windows() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/units.ron");
    let Ok(spec) = SpecDb::load(&path) else {
        return;
    };
    let classes = classgen::build(&spec);
    let get = |sid| classgen::class_index(&classes, sid).unwrap();
    let m18 = get("musketeer18");
    let class = &classes[m18 as usize];
    assert_eq!(class.min_attack_radius(), Fx::from_num(21) / 32); // U:943
    assert_eq!(class.slots()[0].range_min, Fx::ZERO);
    assert_eq!(class.slots()[1].detect_min, Fx::from_num(15) / 2); // U:946
    assert_eq!(class.search_radius(), Fx::from_num(135) / 8);
    let mut hill = World::new(1, Map::open(128, 128), classes.clone());
    hill.map.set_height(32, 32, Fx::ONE);
    let s = shooter(&mut hill, m18, Fx::ZERO, 0);
    victim(&mut hill, get("pikeman"), 50);
    hill.step(&[march(vec![s])]);
    assert_eq!(hill.unit(s).unwrap().chase, None);
    assert!(matches!(
        hill.unit(s).unwrap().order,
        Order::Move { attack: true, .. }
    ));
    for enemy in [get("pikeman"), get("hussar")] {
        for (class, x, slot) in [
            (get("musketeer"), 36, 0),
            (m18, 36, 0),
            (m18, 38, 0),
            (m18, 40, 1),
        ] {
            let mut w = World::new(1, Map::open(128, 128), classes.clone());
            w.set_resources(0, [10_000; sim::NUM_RESOURCES]);
            let s = shooter(&mut w, class, Fx::ONE / 4, 0);
            let p = victim(&mut w, enemy, x);
            w.step(&[march(vec![s])]);
            let u = w.unit(s).unwrap();
            assert_eq!(u.weapon_slot, slot);
            if class == m18 {
                assert_eq!(u.order, auto(p));
                assert_eq!(u.walking, slot == 0);
                if slot == 0 {
                    assert!(u.pos.x > at(32).x);
                }
            } else {
                assert!(matches!(u.order, Order::Move { runaway: true, .. }));
            }
        }
    }
    // §7.5: 6 тайлов вне детекта пули. Для проверки короткого отхода
    // отдельно раскрываем окно детекта, не меняя параметры самого оружия.
    let mut w = World::new(1, Map::open(128, 128), classes.clone());
    w.classes[m18 as usize].weapons[1].detect_min = Fx::ZERO;
    let s = shooter(&mut w, m18, Fx::ONE / 4, 0);
    let p = victim(&mut w, get("pikeman"), 38);
    w.step(&[shoot(s, p)]);
    let u = w.unit(s).unwrap();
    assert_eq!(u.weapon_slot, 1);
    assert!(matches!(u.order, Order::Move { runaway: true, goal, .. }
        if goal.x == at(32).x - Fx::from_num(3) / 4));
}

#[test]
fn four_shooters_keep_their_individual_slots() {
    let mut w = world();
    let ids = (0..4)
        .map(|j| {
            let id = w.spawn(0, CLASS_MUSKETEER, V2::from_int(32, 30 + j));
            w.units[id.index as usize].search_timer = 0;
            id
        })
        .collect::<Vec<_>>();
    let mut rng = w.rng.clone();
    for _ in 0..8 {
        rng.next_u64();
    }
    w.step(&[march(ids.clone())]);
    assert_eq!(w.rng, rng);
    let mut slots = ids
        .iter()
        .map(|id| match w.unit(*id).unwrap().order {
            Order::Move { goal, .. } => goal,
            _ => unreachable!(),
        })
        .collect::<Vec<_>>();
    let (cols, rows) = sim::formation::group_cols_rows(4);
    for row in 0..rows {
        for col in 0..cols {
            let nominal = sim::formation::slot(
                at(64),
                V2::from_int(1, 0),
                40,
                cols,
                rows,
                (row, col),
                false,
            );
            let index = slots
                .iter()
                .position(|&goal| (nominal - goal).len() <= Fx::from_num(33) / 320)
                .unwrap();
            slots.remove(index);
        }
    }
    assert!(slots.is_empty());
    let mut restored = snapshot::load(&snapshot::save(&w).unwrap()).unwrap();
    for _ in 0..650 {
        w.step(&[]);
        restored.step(&[]);
    }
    assert_eq!(snapshot::state_hash(&w), snapshot::state_hash(&restored));
    for id in ids {
        let u = w.unit(id).unwrap();
        assert!(matches!(u.order, Order::Move { arrived: true, goal, .. } if u.pos == goal));
    }
}

#[test]
fn replay_round_trip_keeps_scans_and_the_formation_front() {
    let replay = scenario::formation_battle(1700, 23);
    let restored = sim::Replay::decode(&replay.encode().unwrap()).unwrap();
    assert_eq!(replay.final_hash(), restored.final_hash());
}
