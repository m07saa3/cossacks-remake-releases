//! Пакет «Долги-Ядро-1»: региональный гейт выбора цели / контратаки и стойки
//! guard / runaway. Планка — behavior (спеки `docs/spec/search-enemy.md` §3.6,
//! §5-6, `docs/spec/topology.md` §9). Разбор — `docs/design/m5-region-gate.md`.
//!
//! Все сценарии — открытая карта плюс, где нужно, сплошная стена рельефа
//! поперёк: она делит карту на два региона топологии (тот же приём, что в
//! юнит-тесте `topology::region_equals_flowfield_reachability`). Юнит-искатель
//! спавнится ПЕРВЫМ (индекс 0), поэтому на тике 0 он проходит троттлинг
//! `(tick + index) % 8 == 0` и действительно ищет.

use sim::map::Map;
use sim::scenario::{self, CLASS_MUSKETEER, CLASS_PIKEMAN};
use sim::{Command, Order, Stance, Target, World, V2};

fn tc(x: i32, y: i32) -> V2 {
    Map::tile_center(x, y)
}

/// Обе стороны богаты — мушкет платит железом за выстрел (иначе контратаку не
/// спровоцировать).
fn rich(w: &mut World) {
    w.set_resources(0, [1_000_000; 6]);
    w.set_resources(1, [1_000_000; 6]);
}

/// Стена посередине карты 16×8 (тайл x = 8, все ряды) — два региона.
fn walled() -> World {
    let mut map = Map::open(16, 8);
    for ty in 0..8 {
        map.set_blocked(8, ty, true);
    }
    let mut w = World::new(1, map, scenario::m1_classes());
    rich(&mut w);
    w
}

// ---- Регион-гейт выбора цели (unit.script:4889) -------------------------

/// Рукопашник НЕ берёт целью юнита из другого региона (за стеной цель
/// недостижима, `bmelee` ⇒ `bFlag = False`, unit.script:4886-4889).
#[test]
fn melee_does_not_target_across_wall() {
    let mut w = walled();
    let pike = w.spawn(0, CLASS_PIKEMAN, tc(4, 4));
    let _enemy = w.spawn(1, CLASS_PIKEMAN, tc(12, 4));
    assert_ne!(
        w.region_at(tc(4, 4)),
        w.region_at(tc(12, 4)),
        "стена обязана делить регионы, иначе тест ничего не проверяет"
    );
    w.step(&[]);
    assert!(
        w.unit(pike).unwrap().chase.is_none(),
        "рукопашник не берёт цель из другого региона"
    );
}

/// Контроль: в ОДНОМ регионе тот же рукопашник цель берёт (гейт не «милишник
/// вообще не ищет»).
#[test]
fn melee_targets_in_same_region() {
    let mut w = World::new(1, Map::open(16, 8), scenario::m1_classes());
    rich(&mut w);
    let pike = w.spawn(0, CLASS_PIKEMAN, tc(4, 4));
    let _enemy = w.spawn(1, CLASS_PIKEMAN, tc(10, 4)); // 6 тайлов < detect ~13
    w.step(&[]);
    assert!(
        w.unit(pike).unwrap().chase.is_some(),
        "в одном регионе цель берётся"
    );
}

/// Стрелок берёт цель и в другом регионе, если достаёт оружием (стреляет через
/// стену, `bFlag = True`, unit.script:4886).
#[test]
fn ranged_targets_across_wall_within_range() {
    let mut w = walled();
    let musket = w.spawn(0, CLASS_MUSKETEER, tc(4, 4));
    let _enemy = w.spawn(1, CLASS_PIKEMAN, tc(12, 4)); // 7.5 < 8 < 15
    w.units[musket.index as usize].search_timer = 0;
    assert_ne!(w.region_at(tc(4, 4)), w.region_at(tc(12, 4)));
    w.step(&[]);
    assert!(
        w.unit(musket).unwrap().chase.is_some(),
        "стрелок бьёт через стену в пределах дальности"
    );
}

// ---- Регион-гейт контратаки (miscext2.script:490) -----------------------

/// Жертва за стеной НЕ отвечает обидчику: `_unit_SameRegionExt` в контратаке
/// (miscext2.script:490). Мушкет достаёт через стену, но пикинёр-жертва
/// контратаку не ставит.
#[test]
fn counterattack_blocked_across_wall() {
    let mut w = walled();
    let musket = w.spawn(0, CLASS_MUSKETEER, tc(3, 4)); // индекс 0 — стреляет
    let pike = w.spawn(1, CLASS_PIKEMAN, tc(13, 4)); // 10 тайлов, в дальности 15
    w.units[musket.index as usize].facing = V2::from_int(1, 0);
    for u in &mut w.units {
        u.search_timer = 0;
    }
    let hp0 = w.unit(pike).unwrap().hp;
    // Тик входа в контакт плюс замах мушкетёра `prepare1` — 27 кадров
    // (`animations/aaf/musketeer.aaf:13`) × 41 мс = 1107 мс = 22 тика (кирпичи
    // N-K30, N-K139).
    for _ in 0..23 {
        w.step(&[]);
    }
    assert!(
        w.unit(pike).unwrap().hp < hp0,
        "мушкет обязан попасть через стену — иначе контратаку нечем провоцировать"
    );
    assert!(
        w.unit(pike).unwrap().chase.is_none(),
        "жертва за стеной не отвечает обидчику"
    );
}

/// Контроль: в одном регионе та же жертва отвечает (контратака ставит
/// `attackobj` на обидчика).
#[test]
fn counterattack_allowed_in_same_region() {
    for marching in [false, true] {
        counterattack_at_long_range(marching);
    }
}

fn counterattack_at_long_range(marching: bool) {
    let mut w = World::new(1, Map::open(24, 8), scenario::m1_classes());
    rich(&mut w);
    let musket = w.spawn(0, CLASS_MUSKETEER, tc(3, 4));
    // 14 тайлов: вне searchradius пикинёра (13.125), внутри окна мушкета.
    // Потому приказ ответа мог возникнуть только от нелетального выстрела.
    let pike = w.spawn(1, CLASS_PIKEMAN, tc(17, 4));
    w.units[musket.index as usize].uniqrnd = sim::Fx::ONE / 4; // 14 < 15 − 3·u
    w.units[musket.index as usize].facing = V2::from_int(1, 0);
    // Фаза рождения самопоиска (N-K126) снята: тест про контратаку.
    for u in w.units.iter_mut() {
        u.search_timer = 0;
    }
    if marching {
        w.step(&[Command::Move {
            units: vec![pike],
            goal: tc(21, 4),
            attack: true,
            dir: V2::from_int(1, 0),
        }]);
    } else {
        w.step(&[]);
    }
    for _ in 1..23 {
        w.step(&[]);
    }
    let u = w.unit(pike).unwrap();
    assert!(u.hp < 90);
    assert!(matches!(u.order, Order::Attack { target, lock: false } if target == musket.into()));
    if marching {
        assert!(matches!(
            u.queue.as_slice(),
            [Order::Move { attack: true, .. }]
        ));
    }
    assert_eq!(u.chase, None, "STO взводится в следующей фазе acquire");
    w.step(&[]);
    assert_eq!(
        w.unit(pike).unwrap().chase,
        Some(Target::Unit(musket)),
        "в одном регионе жертва отвечает обидчику"
    );
    assert!(w.unit(pike).unwrap().walking);
    w.step(&[]);
    assert_eq!(w.unit(pike).unwrap().chase, Some(Target::Unit(musket)));
}

// ---- Стойка GUARD (unit.script:5473-5474, 8085-8086) --------------------

/// GUARD режет поиск рукопашника до 2.5 тайла: враг в 3 тайлах не выбирается.
#[test]
fn guard_caps_melee_search_radius() {
    let mut w = World::new(1, Map::open(16, 8), scenario::m1_classes());
    rich(&mut w);
    let pike = w.spawn(0, CLASS_PIKEMAN, tc(4, 4));
    let _far = w.spawn(1, CLASS_PIKEMAN, tc(7, 4)); // 3 тайла > guard 2.5
    w.step(&[Command::SetStance {
        units: vec![pike],
        stance: Stance::Guard,
    }]);
    assert_eq!(w.unit(pike).unwrap().stance, Stance::Guard);
    assert!(
        w.unit(pike).unwrap().chase.is_none(),
        "guard не ищет дальше 2.5 тайла"
    );
}

/// GUARD всё же бьёт врага вплотную (в пределах 2.5 тайла).
#[test]
fn guard_engages_close_enemy() {
    let mut w = World::new(1, Map::open(16, 8), scenario::m1_classes());
    rich(&mut w);
    let pike = w.spawn(0, CLASS_PIKEMAN, tc(4, 4));
    let _near = w.spawn(1, CLASS_PIKEMAN, tc(6, 4)); // 2 тайла < 2.5
    w.step(&[Command::SetStance {
        units: vec![pike],
        stance: Stance::Guard,
    }]);
    assert!(
        w.unit(pike).unwrap().chase.is_some(),
        "guard бьёт врага в 2.5 тайла"
    );
}

// ---- Стойка RUNAWAY (unit.script:7184-7239) -----------------------------

/// RUNAWAY: юнит отходит от близкого врага (кайт). Мушкетёр (minattackradius
/// 7.5) уходит от рукопашника в 2 тайлах — координата по X растёт (враг слева).
#[test]
fn runaway_retreats_from_close_enemy() {
    let mut w = World::new(1, Map::open(16, 8), scenario::m1_classes());
    rich(&mut w);
    let musket = w.spawn(0, CLASS_MUSKETEER, tc(8, 4));
    let _enemy = w.spawn(1, CLASS_PIKEMAN, tc(6, 4)); // 2 тайла < minr 7.5, слева
    let x0 = w.unit(musket).unwrap().pos.x;
    w.step(&[Command::SetStance {
        units: vec![musket],
        stance: Stance::Runaway,
    }]);
    assert!(
        w.unit(musket).unwrap().pos.x > x0,
        "runaway уходит от врага слева — X растёт"
    );
    assert!(
        w.unit(musket).unwrap().chase.is_none(),
        "в отходе цель не приобретается"
    );
}

/// RUNAWAY без врага рядом не двигает юнит: отход включается только у близкого
/// врага (`minattackradius`), иначе юнит стоит.
#[test]
fn runaway_stands_without_close_enemy() {
    let mut w = World::new(1, Map::open(30, 8), scenario::m1_classes());
    rich(&mut w);
    let musket = w.spawn(0, CLASS_MUSKETEER, tc(5, 4));
    let _far = w.spawn(1, CLASS_PIKEMAN, tc(20, 4)); // 15 тайлов > minr 7.5
    let p0 = w.unit(musket).unwrap().pos;
    w.step(&[Command::SetStance {
        units: vec![musket],
        stance: Stance::Runaway,
    }]);
    assert_eq!(
        w.unit(musket).unwrap().pos,
        p0,
        "нет близкого врага — отхода нет, юнит стоит"
    );
}
