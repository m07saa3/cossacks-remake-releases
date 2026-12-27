//! Лечение священника (кирпич N-K17, спека `docs/spec/revision-lib-vs-sim.md`
//! §4; разбор — `docs/design/nk17-priest-heal.md`).
//!
//! Числа класса — `unit.script:1151-1163`: hp 100, «урон» ствола 20
//! (`5*4`), радиус ствола 400 px = 7.5 тайла, `searchradius` 400 px
//! (`:1157` — у `pope` и `mullah` это РАЗНЫЕ числа), материал и `cankill` —
//! только `body`, `objprop.bpriest := True`.
//!
//! Автопоиск священника — это `_unit_SearchEnemyScanCellsLongRange`
//! (`unit.script:5510` → `:4974-5026`): **18 бросков случайной ячейки**, а не
//! обход квадрата. Поэтому цель находится не обязательно на первом тике —
//! тесты ждут первого лечения циклом, а не проверяют тик 0.

use sim::building::Footprint;
use sim::class::{mmask, UnitClass, WeaponClass, KIND_HEAL, MATERIAL_BODY, NUM_KINDS};
use sim::scenario::{self, CLASS_PIKEMAN};
use sim::snapshot::state_hash;
use sim::{BuildingClass, Fx, Map, Order, UnitId, World, V2};

/// Индекс класса священника в наборе [`classes`].
const CLASS_PRIEST: u16 = 6;

fn ratio(n: i32, d: i32) -> Fx {
    Fx::from_num(n) / Fx::from_num(d)
}

/// px → тайлы (1 тайл = 160/3 px, dmscript.global:172).
fn px(v: i32) -> Fx {
    ratio(v * 3, 160)
}

fn tenths(x: i32, y: i32) -> V2 {
    V2::new(ratio(x, 10), ratio(y, 10))
}

/// m1-набор плюс священник шестым классом — ровно то, что даёт `classgen` на
/// спеке `priest` (см. тест `classgen::priest_heal_weapon_reaches_core`).
fn classes() -> Vec<UnitClass> {
    let mut cs = scenario::m1_classes();
    let base = cs[CLASS_PIKEMAN as usize].clone();
    let pike = base.weapon.clone().unwrap();
    cs.push(UnitClass {
        sid: "priest".into(),
        maxhp: 100,
        protection: [0; NUM_KINDS],
        price: [60, 0, 0, 25, 0, 0],
        bpriest: true,
        // `SetObjBaseMaterialCanKill(objprop, body, body, 0,0,0,0)` (:1156).
        material: MATERIAL_BODY,
        kmask: mmask(MATERIAL_BODY),
        weapon: Some(WeaponClass {
            damage: 20,
            // pause = 0 кадров: темп задаёт цикл анимации — `attack0`
            // священника 143..173 = 31 кадр (`priest.aaf:7`). Множитель темпа
            // 0.8 ДЕЛИТ такт актёра (кирпич N-K139): кадр действия атаки —
            // `Round(33 / 0.8)` = 41 мс, цикл 31 × 41 = 1271 мс = 25 тиков
            // (кирпич N-K26, ответ на вопрос N-K17). То же число даёт
            // `classgen` на реальных данных — `classgen::pause("priest")`.
            pause_ticks: 25,
            windup_ticks: 0,
            range_min: Fx::ZERO,
            idle_bonus: Fx::ZERO,
            range_max: px(400),
            detect: px(400),
            detect_min: Fx::ZERO,
            detect_max: px(70_000),
            kind: KIND_HEAL,
            ..pike
        }),
        weapons: Vec::new(),
        search_min: None,
        ..base
    });
    cs
}

/// Мир с набором [`classes`]; раскладка сторон по умолчанию — каждый сам за
/// себя (`World::set_teams(&[])`).
fn world() -> World {
    world_seeded(1)
}

fn world_seeded(seed: u64) -> World {
    World::new(seed, Map::open(32, 32), classes())
}

/// Тики до первого изменения hp цели (поиск вероятностный — см. док модуля).
fn step_until_hp_changes(w: &mut World, t: UnitId, limit: u32) -> u32 {
    let start = w.unit(t).unwrap().hp;
    for tick in 0..limit {
        w.step(&[]);
        if w.unit(t).unwrap().hp != start {
            return tick;
        }
    }
    panic!("hp цели не изменился за {limit} тиков");
}

/// Раненый СВОЙ лечится ровно на `damage` ствола, а каденция — `pause_ticks`
/// (`_misc_DoDamage`, miscext2.script:388-398).
#[test]
fn priest_heals_own_wounded_unit() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PRIEST, tenths(50, 50));
    let t = w.spawn(0, CLASS_PIKEMAN, tenths(55, 50));
    w.units[t.index as usize].hp = 40;

    step_until_hp_changes(&mut w, t, 300);
    assert_eq!(w.unit(t).unwrap().hp, 60, "первое лечение: ровно +20");
    assert_eq!(
        w.unit(p).unwrap().chase,
        Some(t.into()),
        "цель священника — свой раненый"
    );
    for tick in 1..=24 {
        w.step(&[]);
        assert_eq!(w.unit(t).unwrap().hp, 60, "тик {tick}: пауза ствола");
    }
    w.step(&[]);
    assert_eq!(w.unit(t).unwrap().hp, 80, "каденция ровно pause_ticks = 25");
}

/// Лечение — СЫРОЙ урон ствола: `damage := indamage` затирает и `shield`, и
/// защиту строя, и `protection[weapkind]` (`miscext2.script:373`, `390`).
#[test]
fn heal_ignores_shield_and_protection() {
    let mut cs = classes();
    // Броня цели, которой бы хватило, чтобы съесть всё лечение.
    cs[CLASS_PIKEMAN as usize].shield = 50;
    cs[CLASS_PIKEMAN as usize].protection = [100; NUM_KINDS];
    let mut w = World::new(1, Map::open(32, 32), cs);
    let _p = w.spawn(0, CLASS_PRIEST, tenths(50, 50));
    let t = w.spawn(0, CLASS_PIKEMAN, tenths(55, 50));
    w.units[t.index as usize].hp = 10;
    step_until_hp_changes(&mut w, t, 300);
    assert_eq!(w.unit(t).unwrap().hp, 30, "+20 без единого вычета");
}

/// Потолок `maxhp` и «священник закончил приказ» (`miscext2.script:392-398`:
/// `hp := maxhp`, `SetSTO(0)`, `RemoveOrder(0)`, `move_idle`).
#[test]
fn heal_clips_at_maxhp_and_priest_stops() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PRIEST, tenths(50, 50));
    let t = w.spawn(0, CLASS_PIKEMAN, tenths(55, 50));
    w.units[t.index as usize].hp = 85; // 85 + 20 > 90
    step_until_hp_changes(&mut w, t, 300);
    assert_eq!(w.unit(t).unwrap().hp, 90, "клип по maxhp цели");
    assert_eq!(w.unit(p).unwrap().chase, None, "SetSTO(0)");
    assert_eq!(w.unit(p).unwrap().order, Order::Idle, "RemoveOrder(0)");
    // Целую цель священник больше не берёт (`hp < maxhp`, unit.script:4929).
    for _ in 0..100 {
        w.step(&[]);
        assert_eq!(w.unit(t).unwrap().hp, 90);
        assert_eq!(w.unit(p).unwrap().chase, None);
    }
}

/// Раненый ВРАГ священнику не цель: в ячейке проверяется
/// `enemyplmask and myplmask(цели) = 0` (`unit.script:4927`), а сама ячейка
/// сверяется с `myplmask` (`:4850`).
#[test]
fn priest_never_targets_enemy() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PRIEST, tenths(50, 50));
    let e = w.spawn(1, CLASS_PIKEMAN, tenths(55, 50));
    w.units[e.index as usize].hp = 40;
    // Врага держим смирным: тест про ВЫБОР цели священником, а не про то,
    // переживёт ли он двести тиков рядом с пикинёром.
    w.units[e.index as usize].search_enemy = false;
    w.units[e.index as usize].stand_ground = true;
    for _ in 0..200 {
        w.step(&[]);
    }
    assert_eq!(w.unit(p).unwrap().chase, None, "враг не выбирается целью");
    assert_eq!(w.unit(e).unwrap().hp, 40, "и не лечится");
}

/// Целый свой — не цель; и он не отвечает священнику контратакой (гейт
/// `miscext2.script:480` требует, чтобы цель была ВРАГОМ бьющего).
#[test]
fn full_hp_ally_is_not_a_target() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PRIEST, tenths(50, 50));
    let t = w.spawn(0, CLASS_PIKEMAN, tenths(55, 50));
    for _ in 0..200 {
        w.step(&[]);
    }
    assert_eq!(w.unit(p).unwrap().chase, None);
    assert_eq!(w.unit(t).unwrap().hp, 90);
    assert_eq!(
        w.unit(t).unwrap().chase,
        None,
        "цель не бьёт лекаря в ответ"
    );
}

/// Дальше `searchradius` (7.5 тайла) раненый не лечится: гейт `dist <
/// searchdist` применяется к ПОБЕДИТЕЛЮ броска (`unit.script:5514`).
#[test]
fn wounded_beyond_search_radius_is_not_found() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PRIEST, tenths(50, 50));
    let t = w.spawn(0, CLASS_PIKEMAN, tenths(140, 50)); // 9 тайлов
    w.units[t.index as usize].hp = 40;
    for _ in 0..300 {
        w.step(&[]);
    }
    assert_eq!(w.unit(p).unwrap().chase, None);
    assert_eq!(w.unit(t).unwrap().hp, 40);
}

/// СЛЕПОЙ УГОЛ оригинала (`unit.script:4992-4993`): бросок ячейки идёт по
/// формуле `dx := cellx + floor(1 + random*(cellxmax − cellx))`, поэтому
/// ЛЕВЫЙ столбец и ВЕРХНЯЯ строка окна `[x1−rx1, x1+rx1]` не выбираются
/// никогда. Раненый там недостижим автопоиском, хотя лежит внутри
/// `searchradius`.
///
/// Раскладка: священник в тайле (20, 20) — ячейка (5, 5), `rx1 = 2`, окно
/// столбцов `[3, 7]`, бросаются только `[4, 7]`. Тайл 13 — ячейка 3 (слепая),
/// расстояние 7.0 < 7.5; тайл 17 — ячейка 4 (бросается), расстояние 3.0.
#[test]
fn blind_left_column_of_the_window_is_unreachable() {
    // Слепая ячейка: 400 тиков и ноль лечения, на любом сиде.
    for seed in 0..5 {
        let mut w = world_seeded(seed);
        let p = w.spawn(0, CLASS_PRIEST, tenths(205, 205));
        let blind = w.spawn(0, CLASS_PIKEMAN, tenths(135, 205));
        w.units[blind.index as usize].hp = 40;
        for _ in 0..400 {
            w.step(&[]);
        }
        assert_eq!(
            w.unit(p).unwrap().chase,
            None,
            "сид {seed}: слепой столбец не бросается"
        );
        assert_eq!(w.unit(blind).unwrap().hp, 40, "сид {seed}");
    }

    // Контроль: тот же раненый на ячейку правее — находится и лечится.
    let mut w = world();
    let _p = w.spawn(0, CLASS_PRIEST, tenths(205, 205));
    let t = w.spawn(0, CLASS_PIKEMAN, tenths(175, 205));
    w.units[t.index as usize].hp = 40;
    step_until_hp_changes(&mut w, t, 400);
    assert_eq!(w.unit(t).unwrap().hp, 60);
}

/// Ловушка ячейки (`unit.script:4872`, `4931-4935`): перебор начинается со
/// СЛУЧАЙНОГО объекта и обрывается на первом же — раненый он или целый.
/// Вместе с 18 бросками ячейки (`:5454`, `:5510`) это даёт «священник в толпе
/// здоровых берётся за раненого не сразу»: цель находится за несколько
/// заходов самопоиска, но находится всегда.
#[test]
fn healthy_crowd_delays_but_does_not_block_the_search() {
    const RUNS: u64 = 20;
    let mut immediate = 0;
    for seed in 0..RUNS {
        let mut w = world_seeded(seed);
        let p = w.spawn(0, CLASS_PRIEST, tenths(50, 50));
        // Девять целых и один раненый в одной ячейке скан-сетки (4 тайла:
        // тайлы 4..7 по обеим осям).
        let mut wounded = None;
        for k in 0..10i32 {
            let t = w.spawn(0, CLASS_PIKEMAN, tenths(52 + k % 4, 52 + k / 4));
            if k == 7 {
                w.units[t.index as usize].hp = 40;
                wounded = Some(t);
            }
        }
        let wounded = wounded.unwrap();
        let mut found_at = None;
        for tick in 0..2000u32 {
            w.step(&[]);
            if w.unit(p).unwrap().chase == Some(wounded.into()) {
                found_at = Some(tick);
                break;
            }
        }
        let found_at =
            found_at.unwrap_or_else(|| panic!("сид {seed}: раненого не нашли за 2000 тиков"));
        if found_at == 0 {
            immediate += 1;
        }
        // Захват цели предшествует довороту и первому лечению.
        if w.unit(wounded).unwrap().hp == 40 {
            step_until_hp_changes(&mut w, wounded, 20);
        }
        assert!(w.unit(wounded).unwrap().hp > 40, "сид {seed}: не лечит");
    }
    // Без обрыва ячейки цель находилась бы почти в каждом прогоне первым же
    // тиком (шанс попасть в ячейку за 18 бросков ≈ 0.69).
    assert!(
        immediate < RUNS / 2,
        "первым тиком найдено {immediate} из {RUNS} — обрыв ячейки не работает"
    );
}

/// Союзник ДРУГОГО игрока автопоиском не лечится (ячейка сверяется с
/// `myplmask = 1 shl id`, `unit.script:4850`, `player.script:116`), но приказом
/// — лечится: гейт `unit.script:7842` требует лишь «не враг и hp < maxhp».
#[test]
fn ally_of_another_player_is_healed_only_by_order() {
    let mut w = world();
    w.set_teams(&[1, 1]); // игроки 0 и 1 в одной стороне
    let p = w.spawn(0, CLASS_PRIEST, tenths(50, 50));
    let t = w.spawn(1, CLASS_PIKEMAN, tenths(55, 50));
    w.units[t.index as usize].hp = 40;
    for _ in 0..300 {
        w.step(&[]);
    }
    assert_eq!(
        w.unit(p).unwrap().chase,
        None,
        "автопоиск союзника не берёт"
    );
    assert_eq!(w.unit(t).unwrap().hp, 40);

    // Приказ (путь GUI — полоса N-R2; здесь кладём приказ прямо в слот №0).
    w.units[p.index as usize].facing = V2::from_int(1, 0);
    w.units[p.index as usize].order = Order::Attack {
        target: t.into(),
        lock: true,
    };
    w.step(&[]);
    assert_eq!(w.unit(t).unwrap().hp, 60, "приказ лечит союзника");
}

/// `(bsearchenemy) and (not bpriest)` у ЖЕРТВЫ (`miscext2.script:481`):
/// подстреленный священник контратакой НЕ отвечает.
#[test]
fn wounded_priest_does_not_counter_attack() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PRIEST, tenths(50, 50));
    let e = w.spawn(1, CLASS_PIKEMAN, tenths(56, 50));
    for _ in 0..40 {
        w.step(&[]);
    }
    assert!(
        w.unit(p).unwrap().hp < 100,
        "сцена живая: пикинёр бьёт священника"
    );
    assert_eq!(w.unit(p).unwrap().chase, None, "священник не берёт врага");
    assert!(
        !matches!(w.unit(p).unwrap().order, Order::Attack { .. }),
        "контратаки у священника нет (miscext2.script:481)"
    );
    let _ = e;
}

/// `_unit_CanKill` в приказе (`unit.script:193-198`, `8168-8175`): у
/// священника `kmask = body`, поэтому «лечи вот это здание» не исполняется —
/// приказ снимается, hp здания не растёт.
#[test]
fn order_on_own_damaged_building_is_dropped() {
    let mut w = World::new(1, Map::open(32, 32), classes()).with_building_classes(vec![
        BuildingClass::simple("hall", 1_000, Footprint::rect(2, 2)),
    ]);
    let p = w.spawn(0, CLASS_PRIEST, Map::tile_center(18, 20));
    let b = w
        .place_building_forced(0, 0, Map::tile_center(20, 20))
        .expect("здание");
    w.damage_building(b, 500);
    assert_eq!(w.building(b).unwrap().hp, 500);
    w.units[p.index as usize].order = Order::Attack {
        target: b.into(),
        lock: true,
    };
    w.step(&[]);
    assert_eq!(w.building(b).unwrap().hp, 500, "здание не лечится");
    assert_eq!(w.unit(p).unwrap().order, Order::Idle, "приказ снят");
    assert_eq!(w.unit(p).unwrap().chase, None);
}

/// Детерминизм: два одинаковых прогона дают одинаковый state-hash, несмотря
/// на броски ГПСЧ (18 ячеек + кандидат внутри ячейки).
#[test]
fn priest_search_is_deterministic() {
    let run = || {
        let mut w = world();
        w.spawn(0, CLASS_PRIEST, tenths(50, 50));
        for k in 0..6i32 {
            let t = w.spawn(0, CLASS_PIKEMAN, tenths(52 + k, 52));
            w.units[t.index as usize].hp = 40 + k;
        }
        for _ in 0..120 {
            w.step(&[]);
        }
        state_hash(&w)
    };
    assert_eq!(run(), run());
}
