//! Пакет Я2 «Урон»: снаряды, здания в бою, стены и ворота.
//!
//! Спеки — `docs/spec/projectiles.md`, `docs/spec/building-combat.md`,
//! `docs/spec/walls.md`; разбор решений — `docs/design/ya2-damage.md`.
//! Каждое число в тестах подписано ссылкой `файл:строка` оригинала.

use sim::building::{BuildingClass, Footprint};
use sim::class::{
    mmask, UnitClass, WeaponClass, KIND_ARROW, KIND_BULLET, KIND_FIREARROW, MATERIAL_BODY,
    MATERIAL_BUILDING, MATERIAL_WOODWALL, NUM_KINDS,
};
use sim::scenario::{self, CLASS_ARCHER, CLASS_MUSKETEER, CLASS_PIKEMAN};
use sim::weapon;
use sim::{Command, Fx, Map, Target, World, NUM_RESOURCES, V2};

fn ratio(n: i64, d: i64) -> Fx {
    Fx::from_num(n) / Fx::from_num(d)
}

fn tenths(x: i64, y: i64) -> V2 {
    V2::new(ratio(x, 10), ratio(y, 10))
}

/// Мир с ЗАПАСОМ РЕСУРСОВ у обеих сторон. Запас обязателен с круга 2 пакета
/// Я3: у m1-лучника появилась стоимость выстрела «1 дерево»
/// (`objprop.weapon[0].cost[wood] := 1`, unit.script:1003), и на пустом
/// складе он молча не стреляет (`_unit_EnoughResForShot`, :7404-7427).
fn world() -> World {
    let mut w = World::new(1, Map::open(64, 64), scenario::m1_classes());
    rich(&mut w);
    w
}

/// Синтетический «осадный лучник»: тот же archer, но со СЛОТОМ 1 —
/// огненной стрелой (`unit.script:1005-1010`): урон 150, `OSTRELA`,
/// `attmask` по дереву/стенам/зданиям.
///
/// В ядро он сам не попадает: `classgen` кладёт классу ОДИН слот оружия и
/// выбирает самый дальнобойный (у лучника это обычная стрела, 800 px против
/// 600 px у огненной), а `attmask` в `kmask` не входит намеренно
/// (`unit.script:2603-2606`). Поэтому «кто вообще может ударить здание»
/// собирается здесь руками — см. `docs/design/ya2-damage.md` §6.
fn fire_archer() -> UnitClass {
    let mut c = scenario::m1_classes()[CLASS_ARCHER as usize].clone();
    c.sid = "archer_fire".into();
    c.kmask = mmask(MATERIAL_BODY) | mmask(MATERIAL_BUILDING) | mmask(MATERIAL_WOODWALL);
    c.weapon = Some(WeaponClass {
        damage: 150,     // unit.script:1005
        pause_ticks: 78, // 125 кадров = 3.90625 с
        // Замах (N-K30) в этом тесте не участвует: он о формуле урона.
        windup_ticks: 0,
        swap_ticks: [0; 3],
        range_min: ratio(15, 2), // 400 px
        idle_bonus: Fx::ZERO,
        range_max: ratio(600 * 3, 160),
        detect: Fx::from_num(15),
        detect_min: Fx::ZERO, // unit.script:1005 — шестой аргумент 0
        kind: KIND_FIREARROW,
        weapon_type: weapon::W_OSTRELA,
        dispersion: ratio(200 * 3, 160), // unit.script:1007
        detect_max: Fx::ZERO,
        attmask: 0,
        shot_cost: [0; NUM_RESOURCES],
    });
    c
}

/// Каменная стена `eurswa` (unit.script:2258-2265): 50000 hp, материал
/// `building`, `bslowdeath = False`, `shield = 0`, usage hardwall, 2×2
/// полутайла.
fn stone_wall() -> BuildingClass {
    let mut c = BuildingClass::simple("eurswa", 50_000, Footprint::rect(2, 2));
    c.usage = sim::building::USAGE_HARDWALL;
    c.bwall = true;
    c.material = MATERIAL_BUILDING;
    c.clearance = 0;
    c
}

/// Деревянная стена `ukrwwa` (unit.script:2287-2299): 1500 hp, материал
/// `woodwall`, **shield 95**, usage weakwall.
fn wood_wall() -> BuildingClass {
    let mut c = BuildingClass::simple("ukrwwa", 1500, Footprint::rect(2, 2));
    c.usage = sim::building::USAGE_WEAKWALL;
    c.bwall = true;
    c.material = MATERIAL_WOODWALL;
    c.shield = 95;
    c.clearance = 0;
    c
}

/// Ворота `eursga` вариации 14 (вдоль X): 32000 hp, столбы — маска 6×2 с
/// краями, проём — четыре средних полутайла обеих строк
/// (`miscext2.script:1643-1644`).
fn gate14() -> BuildingClass {
    let mask = ["100001".to_string(), "100001".to_string()];
    let mut c = BuildingClass::simple("eursga", 32_000, Footprint::from_mask(&mask));
    c.usage = sim::building::USAGE_HARDWALL;
    c.bwall = true;
    c.bgate = true;
    c.gate_variation = 14;
    c.material = MATERIAL_BUILDING;
    c.clearance = 0;
    c
}

/// ЗАМАХ перед первым выстрелом (кирпич N-K30,
/// [`sim::WeaponClass::windup_ticks`]): вход в состояние `attackN` играет клип
/// `prepare{N}` без единого `actExecuteState`
/// (`animations/acl/infantry.acl:408-441`). Кадр действия атаки —
/// `Round(33 / 0.8)` = 41 мс (множитель ДЕЛИТ такт, кирпич N-K139): у
/// мушкетёра `prepare1` = 27 кадров (`animations/aaf/musketeer.aaf:13`) =
/// 1107 мс = 22 тика, у лучника `prepare0` = 2 кадра (`archer.aaf:10`) =
/// 82 мс = 2 тика. Тик входа в контакт замах ЗАПУСКАЕТ.
const WINDUP_MUSKET: usize = 22;
const WINDUP_ARCHER: usize = 2;

/// Прогнать `n` тиков.
fn run(w: &mut World, n: usize) {
    for _ in 0..n {
        w.step(&[]);
    }
}

fn rich(w: &mut World) {
    for p in 0..2u8 {
        w.set_resources(p, [1_000_000; NUM_RESOURCES]);
    }
}

// ---- 1. Мгновенное оружие -------------------------------------------------

/// `projectiles.md` §12.1. Мушкет — hitscan: `propagation = immediate`
/// (`weapon.script:316`), урон наносится в тот же тик, снаряд не создаётся,
/// промахнуться нельзя. Первому выстрелу предшествует замах `prepare1`
/// (кирпич N-K30), следующий — через 94 тика: 150 кадров паузы = 4.6875 с
/// (квантование по циклу — только для рукопашной, unit.script:8181).
#[test]
fn musket_is_hitscan_no_projectile_no_miss() {
    let mut w = world();
    let m = w.spawn(0, CLASS_MUSKETEER, tenths(100, 100));
    let victim = w.spawn(1, CLASS_PIKEMAN, tenths(200, 100)); // 10 тайлов
                                                              // Первый поиск и вход в prepare1 без предварительного доворота.
    w.units[m.index as usize].search_timer = 0;
    w.units[m.index as usize].facing = V2::from_int(1, 0);
    run(&mut w, 1 + WINDUP_MUSKET);
    assert_eq!(
        sim::projectile::alive(&w),
        0,
        "у immediate-оружия снаряда не бывает"
    );
    assert_eq!(
        w.unit(victim).unwrap().hp,
        90 - (12 - 4),
        "пуля 12 минус protection[bullet] пикинёра 4 (unit.script:634); крит на сиде 1 не выпал"
    );
    assert_eq!(
        w.unit(m).unwrap().cooldown,
        94,
        "пауза 150 кадров = 94 тика: стрелок ждёт её вне состояния атаки"
    );
}

/// Тот же выстрел, но цель ближе `radiusmin = 400 px = 7.5 тайла` — стрелок
/// не стреляет вовсе (`unit.script:8033`).
#[test]
fn musket_does_not_fire_inside_min_range() {
    let mut w = world();
    w.spawn(0, CLASS_MUSKETEER, tenths(100, 100));
    let victim = w.spawn(1, CLASS_PIKEMAN, tenths(150, 100)); // 5 тайлов
    for _ in 0..5 {
        w.step(&[]);
    }
    assert_eq!(
        w.unit(victim).unwrap().hp,
        90,
        "ближе radiusmin выстрела нет"
    );
}

// ---- 2. Летящий снаряд ----------------------------------------------------

/// `projectiles.md` §8 №13 и §12.7: стрела `physvalue 25` летит
/// `25·0.6 = 15` тайлов/с, то есть 15 тайлов ровно за 1 с = 20 тиков.
/// До взрыва цель не теряет ни очка — «мгновенного» урона у снаряда нет.
#[test]
fn arrow_flies_and_hits_only_on_arrival() {
    // Лучник БЕЗ разброса: время полёта считается до точки прицеливания, а
    // разброс её двигает — здесь нужен чистый замер.
    let mut classes = scenario::m1_classes();
    if let Some(wp) = classes[CLASS_ARCHER as usize].weapon.as_mut() {
        wp.dispersion = Fx::ZERO;
    }
    let mut w = World::new(1, Map::open(64, 64), classes);
    rich(&mut w); // дерево на стрелы (unit.script:1003)
    let archer = w.spawn(0, CLASS_ARCHER, tenths(100, 100));
    // unit.script:8017–8022: при u=0 дальность на ходу ровно 15.
    w.units[archer.index as usize].uniqrnd = Fx::ZERO;
    w.units[archer.index as usize].search_timer = 0;
    w.units[archer.index as usize].facing = V2::from_int(1, 0);
    let victim = w.spawn(1, CLASS_PIKEMAN, tenths(250, 100));
    // Тик входа в контакт + замах лучника (2 тика) — и только потом выстрел.
    run(&mut w, 1 + WINDUP_ARCHER);
    assert_eq!(sim::projectile::alive(&w), 1, "снаряд создан");
    let p = w.projectiles.iter().find(|p| p.alive).unwrap();
    assert_eq!(p.dest, tenths(250, 100), "без разброса цель не смещается");
    // 15 тайлов / 15 тайлов·с⁻¹ = 1 с = 20 тиков. Один тик взрывателя уже
    // списан: `projectile::run` идёт в том же тике, что и выстрел.
    assert_eq!(p.fuse, 19);
    assert_eq!(
        w.unit(victim).unwrap().hp,
        90,
        "в момент выстрела урона нет"
    );
    for _ in 0..19 {
        w.step(&[]);
    }
    assert_eq!(w.unit(victim).unwrap().hp, 90, "снаряд ещё в полёте");
    assert_eq!(sim::projectile::alive(&w), 1);
    w.step(&[]);
    assert_eq!(
        sim::projectile::alive(&w),
        0,
        "взрыв ровно через 20 тиков после выстрела"
    );
}

/// `projectiles.md` §12.2: разброс растёт ЛИНЕЙНО с дистанцией, оси
/// независимы (квадрат, не круг), граница `dist · disp_px / 2000`.
/// Для лучника (`disp = 175 px`) на 15 тайлах это ровно ±1.3125.
#[test]
fn dispersion_is_linear_square_and_two_sided() {
    let mut w = world();
    rich(&mut w);
    let shooter = tenths(100, 100);
    let aim = tenths(250, 100); // 15 тайлов
    let limit = ratio(15 * 175, 2000); // 1.3125
    w.spawn(0, CLASS_ARCHER, shooter);
    // Мишени-«кормушки»: каждая живёт один выстрел, зато выстрелов много.
    let mut seen_neg_x = false;
    let mut seen_pos_x = false;
    let mut seen_neg_y = false;
    let mut seen_pos_y = false;
    let mut shots = 0;
    for _ in 0..400 {
        let v = w.spawn(1, CLASS_PIKEMAN, aim);
        while w.unit(v).is_some() && w.projectiles.iter().all(|p| !p.alive) {
            w.step(&[]);
        }
        if let Some(p) = w.projectiles.iter().find(|p| p.alive) {
            let dx = p.dest.x - aim.x;
            let dy = p.dest.y - aim.y;
            assert!(dx.abs() <= limit, "|dx| = {dx} > {limit}");
            assert!(dy.abs() <= limit, "|dy| = {dy} > {limit}");
            seen_neg_x |= dx < Fx::ZERO;
            seen_pos_x |= dx > Fx::ZERO;
            seen_neg_y |= dy < Fx::ZERO;
            seen_pos_y |= dy > Fx::ZERO;
            shots += 1;
        }
        if let Some(u) = w.unit(v) {
            let hp = u.hp;
            let _ = hp;
            // Мишень могла выжить — убираем её, чтобы стрелок стрелял снова.
            w.kill(v);
        }
        for _ in 0..48 {
            w.step(&[]);
        }
        if shots >= 24 {
            break;
        }
    }
    assert!(shots >= 24, "нужно хотя бы 24 выстрела, получено {shots}");
    assert!(
        seen_neg_x && seen_pos_x && seen_neg_y && seen_pos_y,
        "разброс двусторонний по обеим осям"
    );
}

// ---- 3. Урон по площади ---------------------------------------------------

/// `projectiles.md` §12.3: потолок задетых `floor(1+(r/0.35)²)`. Стрела
/// (r = 0.375) задевает не больше ДВУХ целей, сколько бы их ни стояло в
/// точке падения (`miscext2.script:576`, `597-598`).
#[test]
fn area_damage_cap_is_two_for_an_arrow() {
    let mut w = world();
    let shooter = tenths(100, 100);
    w.spawn(0, CLASS_ARCHER, shooter);
    // Восемь целей вплотную друг к другу в точке прицеливания.
    let aim = tenths(250, 100);
    let victims: Vec<_> = (0..8)
        .map(|k| w.spawn(1, CLASS_PIKEMAN, aim + V2::new(ratio(k, 100), Fx::ZERO)))
        .collect();
    // Ждём взрыв.
    let mut fired = false;
    for _ in 0..64 {
        w.step(&[]);
        if !fired && w.projectiles.iter().any(|p| p.alive) {
            fired = true;
        }
        if fired && w.projectiles.iter().all(|p| !p.alive) {
            break;
        }
    }
    let hurt = victims
        .iter()
        .filter(|v| w.unit(**v).is_none_or(|u| u.hp < 90))
        .count();
    assert!(hurt <= 2, "потолок стрелы — 2 цели, задето {hurt}");
}

/// `projectiles.md` §12.5: у площади нет фильтра по владельцу —
/// СВОИ получают урон наравне с чужими (`miscext2.script:583-599`).
/// Проверяем на своих, стоящих в точке падения чужой стрелы.
#[test]
fn area_damage_is_full_friendly_fire() {
    let mut w = world();
    let aim = tenths(250, 100);
    w.spawn(0, CLASS_ARCHER, tenths(100, 100));
    // Цель врага и рядом — СВОЙ пикинёр того же игрока 0.
    w.spawn(1, CLASS_PIKEMAN, aim);
    let friend = w.spawn(0, CLASS_PIKEMAN, aim + V2::new(ratio(2, 100), Fx::ZERO));
    let mut hurt = false;
    for _ in 0..600 {
        w.step(&[]);
        if w.unit(friend).is_none_or(|u| u.hp < 90) {
            hurt = true;
            break;
        }
    }
    assert!(hurt, "свой в радиусе взрыва обязан получить урон");
}

// ---- 4. Здания ------------------------------------------------------------

/// `building-combat.md` §4.3 и `projectiles.md` §12.4: урон по площади
/// **никогда** не задевает здание (`miscext2.script:589`). Обычная стрела
/// летит с `trg = 0`, значит стена под градом стрел не теряет ни очка.
#[test]
fn area_damage_never_touches_buildings() {
    // Разброс убран, чтобы взрыв случался ТОЧНО в центре стены: иначе тест
    // ничего бы не проверял — стрела просто падала бы мимо.
    let mut classes = scenario::m1_classes();
    if let Some(wp) = classes[CLASS_ARCHER as usize].weapon.as_mut() {
        wp.dispersion = Fx::ZERO;
    }
    let mut w = World::new(1, Map::open(64, 64), classes).with_building_classes(vec![wood_wall()]);
    rich(&mut w);
    let wall = w.place_building(1, 0, tenths(240, 100)).unwrap();
    let hp0 = w.building(wall).unwrap().hp;
    let at = w.building(wall).unwrap().pos();
    // Цель лучника СТОИТ В ЦЕНТРЕ СТЕНЫ: точка взрыва совпадает с ней.
    w.spawn(0, CLASS_ARCHER, tenths(100, 100));
    let victim = w.spawn(1, CLASS_PIKEMAN, at);
    // После первого попадания пикинёр не должен уходить с точки взрыва в контратаку.
    w.units[victim.index as usize].search_enemy = false;
    let mut explosions = 0;
    let mut had = false;
    for _ in 0..600 {
        let before = sim::projectile::alive(&w);
        w.step(&[]);
        if before > 0 && sim::projectile::alive(&w) < before {
            explosions += 1;
        }
        had |= w.unit(victim).is_none_or(|u| u.hp < 90);
    }
    assert!(
        explosions >= 5,
        "взрывов должно быть много, было {explosions}"
    );
    assert!(
        had,
        "юнит в точке взрыва урон получает — значит взрыв реален"
    );
    assert_eq!(
        w.building(wall).unwrap().hp,
        hp0,
        "здание невосприимчиво к урону по площади (miscext2.script:589)"
    );
}

/// Обратное: оружие с `buseownerdamage` по ЗДАНИЮ ставит `TProj.trg`
/// (`onaclanimationreachedattack.inc:100-103`), и здание получает прямой
/// урон `damage − shield`. Огненная стрела 150 против `shield = 95`
/// деревянной стены — 55 за попадание.
#[test]
fn fire_arrow_damages_a_building_directly() {
    let mut classes = scenario::m1_classes();
    classes.push(fire_archer());
    let siege = (classes.len() - 1) as u16;
    let mut w = World::new(1, Map::open(64, 64), classes).with_building_classes(vec![wood_wall()]);
    rich(&mut w);
    let wall = w.place_building(1, 0, tenths(200, 100)).unwrap();
    let hp0 = w.building(wall).unwrap().hp;
    let a = w.spawn(0, siege, tenths(100, 100));
    w.step(&[Command::Attack {
        units: vec![a],
        target: Target::Building(wall),
    }]);
    // Выстрел + полёт: OSTRELA — 9 тайлов/с, дистанция 10 тайлов.
    for _ in 0..40 {
        w.step(&[]);
    }
    let dealt = hp0 - w.building(wall).unwrap().hp;
    assert_eq!(dealt, 150 - 95, "урон владельца 150 минус shield 95");
}

/// `building-combat.md` §7.1: здание с `hp <= gc_BuildingSlowDeathHP = 1999`
/// догорает само. У нас `floor(0.05·90)+1 = 5` hp за тик; порог смерти —
/// `hp < 10`.
#[test]
fn building_burns_down_below_the_slow_death_threshold() {
    let mut bc = BuildingClass::simple("hou", 4000, Footprint::rect(4, 4));
    bc.bslowdeath = true;
    let mut w = world().with_building_classes(vec![bc]);
    rich(&mut w);
    let b = w.place_building(0, 0, tenths(200, 200)).unwrap();
    // Ровно на пороге догорания ещё не горит.
    w.buildings[b.index as usize].hp = 2000;
    w.step(&[]);
    assert_eq!(w.building(b).unwrap().hp, 2000, "2000 > 1999 — не горит");
    w.buildings[b.index as usize].hp = 1999;
    w.step(&[]);
    assert_eq!(w.building(b).unwrap().hp, 1999 - 5, "5 hp за тик");
    // 1994 → … → ниже 10: (1994 - 10)/5 = 396.8 ⇒ 397 тиков.
    let mut ticks = 1;
    while w.building(b).is_some() {
        w.step(&[]);
        ticks += 1;
        assert!(ticks < 1000, "здание обязано догореть");
    }
    assert_eq!(ticks, 398, "1999 → смерть за 398 тиков (≈ 20 с)");
}

/// `walls.md` §4.11: стена не проходит «медленную смерть»
/// (`objprop.bslowdeath := False`, unit.script:2278, 2300) — израненный
/// сегмент стоит вечно.
#[test]
fn a_wall_never_burns_down() {
    let mut w = world().with_building_classes(vec![wood_wall()]);
    rich(&mut w);
    let wall = w.place_building(0, 0, tenths(200, 200)).unwrap();
    w.buildings[wall.index as usize].hp = 100;
    for _ in 0..200 {
        w.step(&[]);
    }
    assert_eq!(w.building(wall).unwrap().hp, 100, "стена не догорает");
}

// ---- 5. Кто может бить стену ---------------------------------------------

/// `walls.md` §7.1 и §11.4: пикинёр `SetObjBaseMaterialCanKill(objprop, body,
/// body, woodwall, 0,0,0)` (`unit.script:635`) может бить ДЕРЕВЯННУЮ стену,
/// но не каменную и не здание. Приказ по каменной стене не выдаётся вовсе
/// (`_unit_CanKill`, unit.script:193-198).
#[test]
fn pikeman_can_attack_wood_wall_but_not_stone() {
    let mut w = world().with_building_classes(vec![stone_wall(), wood_wall()]);
    rich(&mut w);
    let stone = w.place_building(1, 0, tenths(210, 100)).unwrap();
    let wood = w.place_building(1, 1, tenths(210, 300)).unwrap();
    let p1 = w.spawn(0, CLASS_PIKEMAN, tenths(200, 100));
    let p2 = w.spawn(0, CLASS_PIKEMAN, tenths(200, 300));
    w.step(&[
        Command::Attack {
            units: vec![p1],
            target: Target::Building(stone),
        },
        Command::Attack {
            units: vec![p2],
            target: Target::Building(wood),
        },
    ]);
    assert_eq!(
        w.unit(p1).unwrap().chase,
        None,
        "по каменной стене приказа нет: материал building не в kmask"
    );
    assert_eq!(
        w.unit(p2).unwrap().chase,
        Some(Target::Building(wood)),
        "по деревянной — есть: woodwall в kmask"
    );
    let hp0 = w.building(wood).unwrap().hp;
    for _ in 0..40 {
        w.step(&[]);
    }
    assert!(
        w.building(wood).unwrap().hp < hp0,
        "деревянная стена получает урон"
    );
    assert_eq!(w.building(stone).unwrap().hp, 50_000, "каменная — ни очка");
}

/// `walls.md` §5.1: у стен `protection[*] = 0`, единственная защита —
/// `shield`. У `ukrwwa` он 95 (`unit.script:2299`), поэтому пика (урон 8)
/// снимает ПОЛ, то есть ровно 1 hp за удар (`miscext2.script:439`).
#[test]
fn wall_shield_clips_pike_damage_to_the_floor() {
    let mut w = world().with_building_classes(vec![wood_wall()]);
    rich(&mut w);
    let wall = w.place_building(1, 0, tenths(210, 100)).unwrap();
    let p = w.spawn(0, CLASS_PIKEMAN, tenths(200, 100));
    w.step(&[Command::Attack {
        units: vec![p],
        target: Target::Building(wall),
    }]);
    let hp0 = w.building(wall).unwrap().hp;
    // Один удар: cooldown пики у нас 10 тиков.
    let mut hits = 0;
    let mut hp = hp0;
    for _ in 0..21 {
        w.step(&[]);
        let now = w.building(wall).unwrap().hp;
        if now != hp {
            hits += 1;
            assert_eq!(hp - now, 1, "8 − 95 < 1 ⇒ пол в 1 hp");
            hp = now;
        }
    }
    assert!(hits >= 2, "за 21 тик пикинёр бьёт минимум дважды");
}

/// `walls.md` §7.4 (`_misc_DoWallDamage`, miscext2.script:223-255): гибель
/// сегмента убивает ВСЕ соседние сегменты в радиусе 1.5 тайла, и цепь
/// ровно одно звено — третий сегмент, стоящий за вторым, выживает.
#[test]
fn wall_death_kills_neighbours_within_one_and_a_half_tiles() {
    let mut w = world().with_building_classes(vec![wood_wall()]);
    rich(&mut w);
    // Сегменты ставятся БЕЗ проверки места: с пакета `sim.walls-build`
    // обычная постановка исполняет блок стен misc.script:4736-4794, а он
    // запрещает одинокий сегмент в двух тайлах от другого без промежуточного
    // (тут ровно этот случай — `c` в двух тайлах от `b`). Проверка правил
    // места живёт в `tests/walls.rs`, здесь речь про цепную смерть.
    let a = w.place_building_forced(0, 0, tenths(200, 200)).unwrap();
    let b = w.place_building_forced(0, 0, tenths(210, 200)).unwrap(); // +1 тайл
    let c = w.place_building_forced(0, 0, tenths(230, 200)).unwrap(); // +3 тайла от a
    w.buildings[a.index as usize].hp = 1;
    // Добиваем сегмент `a` пикой.
    let p = w.spawn(1, CLASS_PIKEMAN, tenths(190, 200));
    w.step(&[Command::Attack {
        units: vec![p],
        target: Target::Building(a),
    }]);
    for _ in 0..20 {
        w.step(&[]);
        if w.building(a).is_none() {
            break;
        }
    }
    assert!(w.building(a).is_none(), "сегмент добит");
    assert!(w.building(b).is_none(), "сосед в 1 тайле утащен цепью");
    assert!(
        w.building(c).is_some(),
        "сегмент в 3 тайлах цепью не задет и не умирает вторым звеном"
    );
}

// ---- 6. Ворота ------------------------------------------------------------

/// `walls.md` §4.9 и §11.6: ворота рождаются ЗАКРЫТЫМИ (`initial.inc:287`),
/// закрытые перекрывают проём, открытые — освобождают, и это одинаково для
/// всех, включая владельца. При смерти проход открывается
/// (`ontagstates.inc:89-90`).
#[test]
fn gate_toggles_passability_of_its_passage() {
    let mut w = world().with_building_classes(vec![gate14()]);
    rich(&mut w);
    let g = w.place_building(0, 0, tenths(200, 200)).unwrap();
    let anchor = w.building(g).unwrap().anchor;
    let passage: Vec<(i32, i32)> = sim::building::gate_passage(14)
        .into_iter()
        .map(|(dx, dz)| (anchor.0 + dx, anchor.1 + dz))
        .collect();
    assert_eq!(passage.len(), 8);
    assert!(
        passage.iter().all(|(x, z)| w.map.blocked_half(*x, *z)),
        "рождённые ворота закрыты"
    );
    assert!(!w.building(g).unwrap().gate_open);

    w.step(&[Command::Gate {
        buildings: vec![g],
        open: true,
    }]);
    assert!(w.building(g).unwrap().gate_open);
    assert!(
        passage.iter().all(|(x, z)| !w.map.blocked_half(*x, *z)),
        "открытые ворота пропускают"
    );

    w.step(&[Command::Gate {
        buildings: vec![g],
        open: false,
    }]);
    assert!(
        passage.iter().all(|(x, z)| w.map.blocked_half(*x, *z)),
        "закрылись обратно"
    );

    // Смерть ворот открывает проход в тот же тик.
    w.demolish_building(g);
    assert!(
        passage.iter().all(|(x, z)| !w.map.blocked_half(*x, *z)),
        "мёртвые ворота проход не держат"
    );
}

/// Столбы ворот (статическая маска `.prop`) остаются непроходимыми в любом
/// состоянии створок: `_misc_OpenCloseGates` помечает их символом `2` —
/// «не трогать» (`miscext2.script:1643`, `1762-1763`).
#[test]
fn gate_pillars_stay_solid_when_open() {
    let mut w = world().with_building_classes(vec![gate14()]);
    rich(&mut w);
    let g = w.place_building(0, 0, tenths(200, 200)).unwrap();
    let anchor = w.building(g).unwrap().anchor;
    w.step(&[Command::Gate {
        buildings: vec![g],
        open: true,
    }]);
    // Маска "100001" × 2 (w = 6, h = 2) центрирована: столбы лежат в
    // смещениях -3 и +2 по X, -1 и 0 по Z (`Footprint::from_mask`).
    for dz in [-1, 0] {
        for dx in [-3, 2] {
            assert!(
                w.map.blocked_half(anchor.0 + dx, anchor.1 + dz),
                "столб ворот проходимым не становится"
            );
        }
    }
}

/// Спека §4.9 / §7.4 «проходимость»: ворота — проём в глухой стене; движение
/// ходит по той же коллизионной сетке, что переключают створки. Свой (и любой)
/// юнит ПРОХОДИТ через открытые ворота и упирается в ЗАКРЫТЫЕ. Это и есть
/// «поведение коллизии при проходе» на уровне юнита, а не только карты.
#[test]
fn unit_walks_through_open_gate_and_stops_at_closed_one() {
    let cross = |open: bool| -> bool {
        let mut w = world().with_building_classes(vec![gate14()]);
        rich(&mut w);
        let g = w.place_building(0, 0, tenths(300, 300)).unwrap();
        let anchor = w.building(g).unwrap().anchor;
        // Глухая стена во всю ширину карты по двум строкам ворот — кроме самих
        // ворот: единственный возможный проход остаётся через их проём.
        for hx in 0..w.map.half_width() as i32 {
            if (anchor.0 - 3..=anchor.0 + 2).contains(&hx) {
                continue; // футпринт ворот — им распоряжаются створки
            }
            w.map.set_tag_both(hx, anchor.1 - 1, sim::map::TAG_TERRAIN);
            w.map.set_tag_both(hx, anchor.1, sim::map::TAG_TERRAIN);
        }
        if open {
            w.step(&[Command::Gate {
                buildings: vec![g],
                open: true,
            }]);
        }
        // Юнит к северу, цель — к югу за воротами, ровно на их оси X.
        let start = sim::building::half_cell_center(anchor.0, anchor.1 - 6);
        let goal = sim::building::half_cell_center(anchor.0, anchor.1 + 6);
        let barrier_y = sim::building::half_cell_center(anchor.0, anchor.1 + 1).y;
        let u = w.spawn(0, CLASS_PIKEMAN, start);
        w.step(&[Command::Move {
            units: vec![u],
            goal,
            attack: false,
            dir: V2::ZERO,
        }]);
        for _ in 0..600 {
            w.step(&[]);
            if w.unit(u).unwrap().pos.y > barrier_y {
                return true; // пересёк барьер к югу
            }
        }
        false
    };
    assert!(cross(true), "через открытые ворота юнит проходит");
    assert!(!cross(false), "закрытые ворота юнит не пропускают");
}

// ---- 7. Башня -------------------------------------------------------------

/// `building-combat.md` §6.5: один выстрел башни — это цепочка `PPOINTTTOW`
/// (`weapon.script:526`) из четырёх звеньев, из которых три ЛЕТЯТ
/// (`PUSSTRELA`, `PUSSTRELA1`, `NUCL2PTOW`), а `SHOTTOWER` — вспышка с
/// нулевым уроном, объекта не создающая.
#[test]
fn tower_shot_is_a_chain_of_three_flying_projectiles() {
    let mut w = world().with_building_classes(vec![scenario::m1_tower_class()]);
    rich(&mut w);
    let tower = w.place_building(0, 0, tenths(200, 200)).unwrap();
    // Цель в окне [10.3125, 28.125] тайла.
    let victim = w.spawn(
        1,
        CLASS_PIKEMAN,
        w.building(tower).unwrap().pos() + V2::from_int(9, 12),
    ); // 15 тайлов
    w.step(&[]);
    assert_eq!(
        w.building(tower).unwrap().chase,
        Some(Target::Unit(victim)),
        "башня сама находит цель (searchradius 1400 px)"
    );
    assert_eq!(
        sim::projectile::alive(&w),
        3,
        "PUSSTRELA + PUSSTRELA1 + ядро"
    );
    assert_eq!(
        w.building(tower).unwrap().cooldown,
        250,
        "пауза 400 кадров = 12.5 с = 250 тиков"
    );
}

/// Долги-Ядро-2 / `building-combat.md` §6.2: выстрел башни СТОИТ железо 10 +
/// уголь 30 (`objprop.weapon[0].cost`, unit.script:2228-2229). Списывается
/// ровно один расход на выстрел, как `_unit_ApplyWeaponCost` (unit.script:8559).
/// Индексы ресурсов: 4 — железо, 5 — уголь (`economy.rs:61-62`).
#[test]
fn tower_shot_costs_iron_and_coal() {
    let mut w = world().with_building_classes(vec![scenario::m1_tower_class()]);
    w.set_resources(0, [0, 0, 0, 0, 100, 100]);
    let tower = w.place_building(0, 0, tenths(200, 200)).unwrap();
    let _victim = w.spawn(
        1,
        CLASS_PIKEMAN,
        w.building(tower).unwrap().pos() + V2::from_int(9, 12),
    ); // 15 тайлов, в кольце
    w.step(&[]);
    assert_eq!(
        w.building(tower).unwrap().cooldown,
        250,
        "выстрел состоялся (пауза 250 тиков)"
    );
    assert_eq!(w.resources(0)[4], 90, "железо 100 − 10");
    assert_eq!(w.resources(0)[5], 70, "уголь 100 − 30");
}

/// Нет боеприпасов — башня НЕ стреляет, но цель держит и кулдаун не ставит:
/// у оригинала при `bEnoughRes = False` ветка выстрела пропускается целиком
/// (unit.script:8525-8564), приказ не снимается, штрафной паузы «нет
/// боеприпасов» (как у юнита) у зданий нет — следующий тик пробует снова.
#[test]
fn tower_without_ammo_holds_fire_and_keeps_target() {
    let mut w = world().with_building_classes(vec![scenario::m1_tower_class()]);
    // Железа хватает, угля нет: расход атомарный, ничего не списывается.
    w.set_resources(0, [0, 0, 0, 0, 100, 5]);
    let tower = w.place_building(0, 0, tenths(200, 200)).unwrap();
    let victim = w.spawn(
        1,
        CLASS_PIKEMAN,
        w.building(tower).unwrap().pos() + V2::from_int(9, 12),
    );
    w.step(&[]);
    assert_eq!(
        w.building(tower).unwrap().chase,
        Some(Target::Unit(victim)),
        "цель держится, а не сбрасывается"
    );
    assert_eq!(sim::projectile::alive(&w), 0, "выстрела нет");
    assert_eq!(
        w.building(tower).unwrap().cooldown,
        0,
        "кулдаун не ставится — следующий тик пробует снова"
    );
    assert_eq!(
        w.resources(0)[4],
        100,
        "железо не тронуто (расход атомарный)"
    );
    assert_eq!(w.resources(0)[5], 5, "уголь не тронут");
}

/// Башня без разброса — для замеров, где важна ТОЧКА попадания.
fn tower_no_dispersion() -> BuildingClass {
    let mut c = scenario::m1_tower_class();
    if let Some(wp) = c.weapon.as_mut() {
        wp.dispersion = Fx::ZERO;
    }
    c
}

/// **Круг 2, дефект 1.** Снаряд с КОНЕЧНЫМ временем жизни взрывается там,
/// где его застало событие, а не в точке прицеливания
/// (`weapon.script:984-985`, `doexplode.inc` берёт собственные `px,py,pz`).
///
/// Картечь башни `PUSSTRELA`/`PUSSTRELA1` живёт 3 и 6 кадров при 12 тайлах/с,
/// то есть рвётся в 1.2 и 2.4 тайла от ствола (`weapon.script:349-350`). До
/// цели на 15 тайлах доходит ТОЛЬКО ядро `NUCL2PTOW` — но не одним ударом, а
/// цепочкой (кирпич N-K94): 340 − protection `cannonball` 40 = 300 от самого
/// ядра, плюс `customexplosions[grass] = PUEXP` (`weapon.script:579`) —
/// 900 − 40 = 860, плюс его же 20..40 отложенных точек `POINTOTVZRIV`
/// (`:550`) по 100 без вычета брони, из которых в круг 0.28125 тайла вокруг
/// цели попадает только часть.
/// А юнит, стоящий в 2.4 тайла от бойницы, получает вторую «дробину»:
/// 256 − 40 = 216 (у `PUSSTRELA1` ни `childs`, ни `customexplosions` нет).
#[test]
fn tower_canister_bursts_near_the_muzzle_and_only_the_ball_reaches_the_target() {
    let mut w = world().with_building_classes(vec![tower_no_dispersion()]);
    rich(&mut w);
    let tower = w.place_building(0, 0, tenths(200, 200)).unwrap();
    let at = w.building(tower).unwrap().pos();
    // Ближний — ровно в точке разрыва второй «дробины» (2.4 тайла),
    // дальний — в 15 тайлах, внутри окна [10.3125, 28.125].
    let far = w.spawn(1, CLASS_PIKEMAN, at + V2::from_int(9, 12));
    let mut preview = w.clone();
    preview.step(&[]);
    let pellet = preview
        .projectiles
        .iter()
        .find(|p| p.weapon == weapon::W_PUSSTRELA1)
        .unwrap();
    let near = w.spawn(1, CLASS_PIKEMAN, pellet.burst(&preview.weapons));
    // Обоим завышен hp: 90 у пикинёра меньше и ядра (300), и «дробины» (216),
    // а измерять надо ВЕЛИЧИНУ урона, а не факт смерти.
    let hp0 = 5000;
    w.units[near.index as usize].hp = hp0;
    w.units[far.index as usize].hp = hp0;
    w.step(&[]);
    assert_eq!(
        w.building(tower).unwrap().chase,
        Some(Target::Unit(far)),
        "ближний в мёртвой зоне целью не становится"
    );
    assert_eq!(sim::projectile::alive(&w), 3);
    let pellet = w
        .projectiles
        .iter()
        .find(|p| p.weapon == weapon::W_PUSSTRELA1)
        .unwrap();
    assert_eq!(w.unit(near).unwrap().pos, pellet.burst(&w.weapons));
    // Меряем урон ровно в тик разрыва по фактическому взрывателю ядра.
    // Отложенные точки POINTOTVZRIV срабатывают позже (miscext2.script:703-704).
    let fuse = w
        .projectiles
        .iter()
        .find(|p| p.weapon == weapon::W_NUCL2PTOW)
        .unwrap()
        .fuse;
    for _ in 0..=fuse {
        w.step(&[]);
    }
    assert_eq!(sim::projectile::alive(&w), 0, "вся цепочка отработала");
    let after_burst = hp0 - w.unit(far).unwrap().hp;
    for _ in 0..14 {
        w.step(&[]);
    }
    assert!(
        w.simulate_points.slots.is_empty(),
        "отложенные точки отработали"
    );
    assert_eq!(
        after_burst, 1160,
        "в тик разрыва: 300 (NUCL2PTOW) + 860 (PUEXP)"
    );
    let total = hp0 - w.unit(far).unwrap().hp;
    // Сколько из 20..40 точек ляжет на цель (смещение `rnd·1.3` при
    // `rnd ≈ 0.36 ± 0.2125`, радиус точки 0.28) — дело сида. В поток
    // добавились четыре выбора бойниц (weapon.script:509,511,515–516,1116–1118).
    assert_eq!(
        total, 1960,
        "цепочка ядра: 300 (NUCL2PTOW) + 860 (PUEXP) + 8×100 (POINTOTVZRIV)"
    );
    assert_eq!(
        hp0 - w.unit(near).unwrap().hp,
        216,
        "ближнему достаётся картечь PUSSTRELA1: 256 − 40"
    );
}

/// **Круг 2, дефект 2.** Ближняя граница окна поиска у здания —
/// `detectradiusmin` (`unit.script:6354`, у башни 550 px = 10.3125 тайла,
/// `unit.script:2227`), а не `radiusmin`. Юнит в мёртвой зоне целью НЕ
/// становится, поэтому «глушитель» под стеной башню не выключает.
#[test]
fn tower_ignores_a_jammer_inside_its_dead_zone() {
    let mut w = world().with_building_classes(vec![tower_no_dispersion()]);
    rich(&mut w);
    let tower = w.place_building(0, 0, tenths(200, 200)).unwrap();
    let at = w.building(tower).unwrap().pos();
    // Глушитель в 2.8 тайла — ближе detectradiusmin; жертва в 15 тайлах.
    let jammer = w.spawn(1, CLASS_PIKEMAN, at + V2::new(Fx::ZERO, -ratio(28, 10)));
    let victim = w.spawn(1, CLASS_PIKEMAN, at + V2::from_int(9, 12));
    // Жертве завышен hp, чтобы пережить несколько залпов: считаем ВЫСТРЕЛЫ.
    let hp0 = 5000;
    w.units[victim.index as usize].hp = hp0;
    let mut shots = 0;
    let mut hp = hp0;
    for _ in 0..600 {
        w.step(&[]);
        assert_ne!(
            w.building(tower).unwrap().chase,
            Some(Target::Unit(jammer)),
            "цель в мёртвой зоне не выбирается НИКОГДА"
        );
        let now = w.unit(victim).map_or(0, |u| u.hp);
        if now != hp {
            shots += 1;
            hp = now;
        }
    }
    assert!(
        shots >= 2,
        "за 600 тиков башня обязана выстрелить минимум дважды (пауза 250), было {shots}"
    );
    assert!(
        w.unit(jammer).is_some(),
        "глушитель цел: картечь рвётся в 1.2 и 2.4 тайла, он в 2.8"
    );
}

/// Обратная половина того же правила: цель В КОЛЬЦЕ
/// `[detectradiusmin, searchradius]` берётся, и цель, вошедшая в мёртвую
/// зону, сбрасывается.
#[test]
fn tower_takes_targets_in_the_ring_and_drops_them_in_the_dead_zone() {
    let mut w = world().with_building_classes(vec![tower_no_dispersion()]);
    rich(&mut w);
    let tower = w.place_building(0, 0, tenths(200, 200)).unwrap();
    let at = w.building(tower).unwrap().pos();
    // 11 тайлов — внутри кольца (10.3125 … 26.25).
    let v = w.spawn(1, CLASS_PIKEMAN, at + V2::new(Fx::ZERO, Fx::from_num(11)));
    w.step(&[]);
    assert_eq!(w.building(tower).unwrap().chase, Some(Target::Unit(v)));
    // Двигаем цель в мёртвую зону — башня её отпускает.
    w.units[v.index as usize].pos = at + V2::new(Fx::ZERO, Fx::from_num(5));
    w.step(&[]);
    assert_eq!(
        w.building(tower).unwrap().chase,
        None,
        "цель, вошедшая в мёртвую зону, сбрасывается, а не занимает слот"
    );
}

/// `building-combat.md` §4.1: пехота башню атаковать не может — материала
/// `building` нет в её `kmask`; и контратаковать её она тоже не станет
/// (`_unit_CanKill(trgHnd, goHnd)`, miscext2.script:481), иначе мушкетёры
/// вечно бежали бы к башне.
#[test]
fn infantry_never_chases_a_tower_even_under_its_fire() {
    let mut w = world().with_building_classes(vec![scenario::m1_tower_class()]);
    rich(&mut w);
    let tower = w.place_building(0, 0, tenths(200, 200)).unwrap();
    let p = w.spawn(
        1,
        CLASS_PIKEMAN,
        w.building(tower).unwrap().pos() + V2::from_int(9, 12),
    );
    for _ in 0..300 {
        w.step(&[]);
        if w.unit(p).is_none() {
            break;
        }
        assert_ne!(
            w.unit(p).unwrap().chase,
            Some(Target::Building(tower)),
            "пикинёр не берёт башню целью ни сам, ни в ответ на обстрел"
        );
    }
}

// ---- 7а. Цепочка `childs` рамной пушки (круг 2 пакета Я3) ----------------

/// `weapon.script:568-569`: граната рамной пушки `PPOINTTFRAME` (500 урона,
/// 20 px) при взрыве рождает `PU4FRAMEGRE` (10 урона, 1 px, :390), а тот —
/// `POINTOTVZRIVFRAME` (110 урона, 32 px, `random1`, :391). Осколок бьёт
/// ШИРЕ самой гранаты (0.6 тайла против 0.375), поэтому наблюдается он
/// именно на второй цели — той, до которой граната не достаёт.
///
/// Каталог был оборван на `weapon.script:560` (RED-находка судьи), и до
/// круга 2 добавки не существовало вовсе.
#[test]
fn framegun_grenade_spawns_its_fragment_chain() {
    // Стрелок с гранатой рамной пушки и БЕЗ разброса: точка взрыва обязана
    // совпасть с позицией цели, иначе замер расстояний ничего не значит.
    let mut shooter = scenario::m1_classes()[CLASS_ARCHER as usize].clone();
    shooter.sid = "framegun_like".into();
    shooter.shot_cost = [0; NUM_RESOURCES];
    shooter.weapon = Some(WeaponClass {
        damage: 1,         // не используется: у PPOINTTFRAME нет buseownerdamage (:446)
        pause_ticks: 1000, // один выстрел на весь тест
        windup_ticks: 0,
        swap_ticks: [0; 3],
        range_min: Fx::ZERO,
        idle_bonus: Fx::ZERO,
        range_max: Fx::from_num(15),
        detect: Fx::from_num(15),
        detect_min: Fx::ZERO,
        kind: KIND_BULLET,
        weapon_type: weapon::W_PPOINTTFRAME,
        dispersion: Fx::ZERO,
        detect_max: Fx::ZERO,
        attmask: 0,
        shot_cost: [0; NUM_RESOURCES],
    });
    // Мишень: много hp и нулевая защита — урон читается прямо в очках.
    let mut dummy = scenario::m1_classes()[CLASS_PIKEMAN as usize].clone();
    dummy.sid = "dummy".into();
    dummy.maxhp = 10_000;
    dummy.protection = [0; NUM_KINDS];
    dummy.weapon = None;
    let mut w = World::new(1, Map::open(64, 64), vec![shooter, dummy]);
    w.spawn(0, 0, tenths(100, 100));
    // Цель ровно в 10 тайлах; вторая — в 0.5 тайла от неё: дальше радиуса
    // гранаты (0.375) и ближе радиуса осколка (0.6).
    let a = w.spawn(1, 1, tenths(200, 100));
    let b = w.spawn(1, 1, tenths(205, 100));
    for _ in 0..60 {
        w.step(&[]);
    }
    let hp = |id| w.unit(id).map(|u| u.hp).unwrap_or(0);
    // Цель в эпицентре: 500 (граната) + 10 (`PU4FRAMEGRE`, 1 px) + 110
    // (осколок) = 620.
    assert_eq!(10_000 - hp(a), 620, "эпицентр");
    // Соседка ловит ТОЛЬКО осколок — до круга 2 она не теряла ни очка.
    assert_eq!(10_000 - hp(b), 110, "добавка осколка");
}

/// `weapon.script:563`: третья «дробина» органки `PUSSTRELA2` (128 урона,
/// 75 px, рвётся через 8 тиков) роняет `PUSSTRELA3` — ВНЕШНЕЕ КОЛЬЦО
/// КАРТЕЧИ: 112 урона в 100 px = 1.875 тайла (:352). Кольцо шире самой
/// «дробины» (1.40625), и наблюдается оно ровно в этом зазоре.
#[test]
fn organ_gun_canister_has_an_outer_ring() {
    let mut shooter = scenario::m1_classes()[CLASS_ARCHER as usize].clone();
    shooter.sid = "multicannon_like".into();
    shooter.shot_cost = [0; NUM_RESOURCES];
    shooter.weapon = Some(WeaponClass {
        damage: 1,
        pause_ticks: 1000,
        windup_ticks: 0,
        swap_ticks: [0; 3],
        range_min: Fx::ZERO,
        idle_bonus: Fx::ZERO,
        range_max: Fx::from_num(15),
        detect: Fx::from_num(15),
        detect_min: Fx::ZERO,
        kind: KIND_BULLET,
        // `PSMPOINTT` — «держатель» выстрела органки (weapon.script:344):
        // рвётся у ствола и порождает sync-тройку дробин (:528).
        weapon_type: weapon::W_PSMPOINTT,
        dispersion: Fx::ZERO,
        detect_max: Fx::ZERO,
        attmask: 0,
        shot_cost: [0; NUM_RESOURCES],
    });
    let mut dummy = scenario::m1_classes()[CLASS_PIKEMAN as usize].clone();
    dummy.sid = "dummy".into();
    dummy.maxhp = 10_000;
    dummy.protection = [0; NUM_KINDS];
    dummy.weapon = None;
    let mut w = World::new(1, Map::open(64, 64), vec![shooter, dummy]);
    let gun = w.spawn(0, 0, tenths(100, 100));
    // Цель — в 10 тайлах; картечь до неё не долетает вовсе (дробины живут
    // 2/4/8 тиков при 12 тайлах/с, то есть 1.2/2.4/4.8 тайла).
    let far = w.spawn(1, 1, tenths(200, 100));
    // Свидетель в 6.5 тайла: до взрыва третьей дробины (4.8) ему 1.7 тайла —
    // ВНЕ её радиуса 1.40625 и ВНУТРИ кольца 1.875.
    let ring = w.spawn(1, 1, tenths(165, 100));
    w.step(&[Command::Attack {
        units: vec![gun],
        target: Target::Unit(far),
    }]);
    for _ in 0..60 {
        w.step(&[]);
    }
    let hp = |id| w.unit(id).map(|u| u.hp).unwrap_or(0);
    assert_eq!(10_000 - hp(far), 0, "картечь до цели не долетает");
    assert_eq!(10_000 - hp(ring), 112, "внешнее кольцо `PUSSTRELA3`");
}

// ---- 8. Детерминизм и состояние ------------------------------------------

/// Снаряды — состояние мира: они обязаны переживать снапшот и попадать в
/// state-hash (CLAUDE.md, п. 4).
#[test]
fn projectiles_survive_snapshot_and_change_the_hash() {
    let mut w = world();
    let archer = w.spawn(0, CLASS_ARCHER, tenths(100, 100));
    w.units[archer.index as usize].uniqrnd = Fx::ZERO;
    w.units[archer.index as usize].search_timer = 0;
    w.units[archer.index as usize].facing = V2::from_int(1, 0);
    w.spawn(1, CLASS_PIKEMAN, tenths(250, 100));
    run(&mut w, 1 + WINDUP_ARCHER); // замах лучника (N-K30)
    assert_eq!(sim::projectile::alive(&w), 1);

    let bytes = sim::snapshot::save(&w).unwrap();
    let mut restored = sim::snapshot::load(&bytes).unwrap();
    assert_eq!(sim::projectile::alive(&restored), 1);
    assert_eq!(
        sim::snapshot::state_hash(&w),
        sim::snapshot::state_hash(&restored)
    );
    // И шагают они одинаково.
    for _ in 0..40 {
        w.step(&[]);
        restored.step(&[]);
    }
    assert_eq!(
        sim::snapshot::state_hash(&w),
        sim::snapshot::state_hash(&restored),
        "снапшот со снарядами восстанавливается бит-в-бит"
    );

    // Снаряд в полёте отличает состояние: мир без него хэшируется иначе.
    let mut empty = world();
    empty.spawn(0, CLASS_ARCHER, tenths(100, 100));
    empty.spawn(1, CLASS_PIKEMAN, tenths(250, 100));
    assert_ne!(
        sim::snapshot::state_hash(&empty),
        sim::snapshot::state_hash(&sim::snapshot::load(&bytes).unwrap())
    );
}

/// `projectiles.md` §12.9: два прогона сценария со стрелками дают
/// одинаковый state-hash — все броски (разброс, крит) идут из `World::rng`
/// в фиксированном порядке обхода.
#[test]
fn archer_volley_is_deterministic() {
    let a = scenario::archer_volley(300, 7);
    let b = scenario::archer_volley(300, 7);
    assert_eq!(a.clone().final_hash(), b.clone().final_hash());
    // И тот же сид с другим числом тиков расходится — тест не тавтология.
    let c = scenario::archer_volley(301, 7);
    assert_ne!(a.clone().final_hash(), c.clone().final_hash());
}

/// `uniqrnd` — КОНСТАНТА экземпляра (`unit.script:2726`): она разыгрывается
/// один раз при рождении и больше не меняется, значит «сила критов»
/// конкретного стрелка постоянна.
#[test]
fn uniqrnd_is_a_constant_of_the_instance() {
    let mut w = world();
    let a = w.spawn(0, CLASS_MUSKETEER, tenths(100, 100));
    let b = w.spawn(0, CLASS_MUSKETEER, tenths(120, 100));
    let (ra, rb) = (w.unit(a).unwrap().uniqrnd, w.unit(b).unwrap().uniqrnd);
    assert_ne!(ra, rb, "два юнита получают разные значения");
    assert!(ra >= Fx::ZERO && ra < Fx::ONE, "RandomExt ∈ [0, 1)");
    for _ in 0..50 {
        w.step(&[]);
    }
    assert_eq!(w.unit(a).unwrap().uniqrnd, ra, "значение не меняется");
}

/// `projectiles.md` §8 №15: крит — 5 % для пули/стрелы по НЕ-зданию,
/// прибавка `floor(uniqrnd·500)`. Мушкетёр против пикинёра (90 hp, урон 12)
/// без крита не убивает никогда; с критом ≥ 78 — убивает с первого выстрела.
/// Считаем долю таких смертей на большой выборке.
#[test]
fn headshot_fires_about_five_percent_of_the_time() {
    let mut kills = 0;
    let mut shots = 0;
    for seed in 0..400u64 {
        let mut w = World::new(seed, Map::open(32, 32), scenario::m1_classes());
        // Выстрел мушкетёра стоит 2 железа и 4 угля (unit.script:776-777,
        // введено пакетом Ядро-1) — иначе он молчит и критов не будет вовсе.
        w.set_resources(0, [1000; sim::NUM_RESOURCES]);
        let m = w.spawn(0, CLASS_MUSKETEER, tenths(50, 50));
        let v = w.spawn(1, CLASS_PIKEMAN, tenths(150, 50));
        // uniqrnd стрелка должен быть достаточно велик, чтобы крит убивал:
        // 12 - 4 + floor(u*500) >= 90  ⇒  u >= 0.164.
        if w.unit(m).unwrap().uniqrnd < Fx::from_num(2) / 10 {
            continue;
        }
        shots += 1;
        // Замах мушкетёра — выстрел на тике WINDUP_MUSKET (N-K30).
        run(&mut w, 1 + WINDUP_MUSKET);
        if w.unit(v).is_none() {
            kills += 1;
        }
    }
    assert!(shots > 200, "выборка мала: {shots}");
    // 5 % от выборки; допускаем широкий коридор — это проверка порядка
    // величины, а не точного значения ГПСЧ.
    let pct = kills * 100 / shots;
    assert!(
        (1..=12).contains(&pct),
        "доля критов {pct}% не похожа на 5% ({kills} из {shots})"
    );
}

/// Тот же крит по ЗДАНИЮ не срабатывает никогда: `bCanHeadShot` требует
/// `not bbuilding` (`miscext2.script:334`). Огненная стрела (150) по
/// деревянной стене (shield 95) всегда снимает ровно 55.
#[test]
fn buildings_never_take_headshots() {
    let mut classes = scenario::m1_classes();
    classes.push(fire_archer());
    let siege = (classes.len() - 1) as u16;
    for seed in 0..40u64 {
        let mut w = World::new(seed, Map::open(64, 64), classes.clone())
            .with_building_classes(vec![wood_wall()]);
        rich(&mut w);
        let wall = w.place_building(1, 0, tenths(200, 100)).unwrap();
        let hp0 = w.building(wall).unwrap().hp;
        let a = w.spawn(0, siege, tenths(100, 100));
        // Во всей выборке проверяем урон по стене из окна огня.
        w.units[a.index as usize].uniqrnd = Fx::ONE / 4;
        w.step(&[Command::Attack {
            units: vec![a],
            target: Target::Building(wall),
        }]);
        for _ in 0..40 {
            w.step(&[]);
        }
        assert_eq!(
            hp0 - w.building(wall).unwrap().hp,
            55,
            "по зданию урон детерминирован: 150 − 95, без крита"
        );
    }
}

/// `class.rs::kmask_from_can_kill` — буквальная ловушка оригинала
/// (`unit.script:548-569`): индексом служит ЗНАЧЕНИЕ аргумента.
#[test]
fn kmask_uses_argument_values_as_indices() {
    use sim::class::kmask_from_can_kill;
    // пикинёр: (body, body, woodwall, 0,0,0) — unit.script:635
    assert_eq!(
        kmask_from_can_kill(&[1, 1, 6, 0, 0, 0]),
        mmask(MATERIAL_BODY) | mmask(MATERIAL_WOODWALL)
    );
    // мушкетёр: (body, body, 0,0,0,0) — unit.script:781. Ноль не «пропуск»,
    // а гашение cankill[0]; поэтому материала none в маске нет.
    assert_eq!(
        kmask_from_can_kill(&[1, 1, 0, 0, 0, 0]),
        mmask(MATERIAL_BODY)
    );
    // башня: (building, body, wood, woodwall, iron, building) — unit.script:2233
    assert_eq!(
        kmask_from_can_kill(&[2, 1, 3, 6, 5, 2]),
        mmask(1) | mmask(3) | mmask(6) | mmask(5) | mmask(2)
    );
    // барабанщик: (body, 0,0,0,0,0) — unit.script:1122: не бьёт никого.
    assert_eq!(kmask_from_can_kill(&[1, 0, 0, 0, 0, 0]), 0);
}

/// Класс `UnitClass::protection` — шесть столбцов `SetObjBaseProtection`
/// (`unit.script:510-518`); виды урона за их пределами (`firearrow`,
/// `mortarball`, `none`) защиты не имеют НИКОГДА.
#[test]
fn kinds_without_a_protection_column_are_always_zero() {
    use sim::class::{protection_of, KIND_MORTARBALL, KIND_NONE};
    let p: [i32; NUM_KINDS] = [3, 2, 4, 210, 6, 40];
    assert_eq!(protection_of(&p, KIND_ARROW), 6);
    assert_eq!(protection_of(&p, KIND_BULLET), 4);
    assert_eq!(protection_of(&p, KIND_FIREARROW), 0);
    assert_eq!(protection_of(&p, KIND_MORTARBALL), 0);
    assert_eq!(protection_of(&p, KIND_NONE), 0);
}
