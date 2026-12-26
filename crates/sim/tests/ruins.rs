//! Руины: стадии смерти здания и занятость клеток (кирпич N-R1-d).
//!
//! Спека — `docs/spec/revision-lib-sweep.md` §4.3 и §6 п. 3,
//! `docs/spec/building-combat.md` §7.2-7.4; разбор — `docs/design/nr1d-ruins.md`.
//! Все числа сверены по Steam-копии оригинала, ссылки `файл:строка` — в
//! `crates/sim/src/ruins.rs`.

use sim::building::{half_cell_center, USAGE_HARDWALL, USAGE_MINE};
use sim::ruins::{
    total_ticks, DEATHTIME_0_SEC, DEATHTIME_1_SEC, STAGE_0_TICKS, STAGE_1_TICKS, STAGE_RUBBLE_0,
    STAGE_RUBBLE_1, WALL_DEATHTIME_SEC,
};
use sim::snapshot::{load, save, state_hash};
use sim::{BuildingClass, Command, Footprint, Fx, Map, Order, PlaceError, World, TICK_RATE, V2};

/// Обычное здание (ратуша) — без особого usage.
const HALL: u16 = 0;
/// Шахта: `usage = gc_obj_usage_mine` (dmscript.global:314) — ей сроки ×2.
const MINE: u16 = 1;
/// Сегмент каменной стены: `bwall` (unit.script:2264) — руин не оставляет.
const WALL: u16 = 2;

fn classes() -> Vec<BuildingClass> {
    let mut hall = BuildingClass::simple("hall", 1000, Footprint::rect(4, 4));
    hall.clearance = 0;
    let mut mine = BuildingClass::simple("gol", 1000, Footprint::rect(4, 4));
    mine.clearance = 0;
    mine.usage = USAGE_MINE;
    let mut wall = BuildingClass::simple("eurswa", 1000, Footprint::rect(2, 2));
    wall.clearance = 0;
    wall.usage = USAGE_HARDWALL;
    wall.bwall = true;
    vec![hall, mine, wall]
}

fn world() -> World {
    World::new(9, Map::open(64, 64), sim::scenario::m1_classes()).with_building_classes(classes())
}

/// На КАКОМ тике (считая от тика смерти) клетка якоря освобождается.
/// Ноль — освободилась в сам тик смерти, как у стены.
fn free_on_tick(w: &mut World, hx: i32, hz: i32) -> u64 {
    let death = w.tick;
    // Потолок с запасом: длиннее самого долгого срока (шахта, 2400).
    let cap = death + u64::from(4 * (STAGE_0_TICKS + STAGE_1_TICKS));
    while w.tick <= cap {
        if w.map.occupancy_half(hx, hz) == 0 {
            return w.tick - death;
        }
        let t = w.tick;
        w.step(&[]);
        if w.map.occupancy_half(hx, hz) == 0 {
            return t - death;
        }
    }
    panic!("клетка ({hx}, {hz}) так и не освободилась");
}

/// Числа оригинала: `gc_building_deathtime_0/1 = 30` (dmscript.global:183-184),
/// `gc_unit_deathtime_3 = 4` (dmscript.global:190). В наших тиках при
/// `TICK_RATE = 20` это 600 + 600 = 1200.
#[test]
fn deathtime_constants_match_the_script() {
    assert_eq!(DEATHTIME_0_SEC, 30);
    assert_eq!(DEATHTIME_1_SEC, 30);
    assert_eq!(WALL_DEATHTIME_SEC, 4);
    assert_eq!(STAGE_0_TICKS, 30 * TICK_RATE);
    assert_eq!(STAGE_1_TICKS, 30 * TICK_RATE);
    assert_eq!(STAGE_0_TICKS + STAGE_1_TICKS, 1200);
}

/// §6 п. 3: клетки футпринта ратуши непроходимы РОВНО 1200 тиков после
/// смерти, шахты — 2400, сегмента стены — 0.
#[test]
fn footprint_stays_occupied_for_the_full_two_stages() {
    for (class, want) in [(HALL, 1200), (MINE, 2400), (WALL, 0)] {
        let mut w = world();
        let id = w
            .place_building(0, class, half_cell_center(20, 20))
            .expect("здание встаёт в чистом поле");
        assert_eq!(w.map.occupancy_half(20, 20), 1);
        w.demolish_building(id);
        assert!(w.building(id).is_none(), "слот здания свободен сразу");
        assert_eq!(
            free_on_tick(&mut w, 20, 20),
            want,
            "класс {class}: срок занятости клеток"
        );
        // `total_ticks` считает тот же срок независимо от `run` — сверяем,
        // чтобы предсказание не разъехалось с наблюдаемой занятостью.
        assert_eq!(
            u64::from(total_ticks(&w, class, true)),
            want,
            "класс {class}: прогноз"
        );
    }
}

/// Недострой, убитый в стадии рождения (`iOldEssential = birth`,
/// settagstates.inc:34-40): сразу `visual_stage_1` и `DeathStage2` через
/// `gc_building_deathtime_1` — 600 тиков, БЕЗ удвоения у шахты (в этой ветке
/// множителя нет вовсе).
#[test]
fn foundation_skips_the_first_stage_and_never_doubles() {
    for class in [HALL, MINE] {
        let mut w = world();
        let id = w
            .place_foundation(0, class, half_cell_center(20, 20))
            .expect("фундамент встаёт");
        w.demolish_building(id);
        assert_eq!(w.ruins().len(), 1);
        assert_eq!(
            w.ruins()[0].stage,
            STAGE_RUBBLE_1,
            "недострой начинается со второй стадии"
        );
        assert_eq!(free_on_tick(&mut w, 20, 20), 600, "класс {class}");
        assert_eq!(total_ticks(&w, class, false), 600, "класс {class}: прогноз");
    }
}

/// Стадии переключаются на своих сроках: `visual_stage_0` → `DeathStage1`
/// через 30 с → `visual_stage_1` → `DeathStage2` ещё через 30 с.
#[test]
fn stages_switch_on_their_own_deadlines() {
    let mut w = world();
    let id = w.place_building(0, HALL, half_cell_center(20, 20)).unwrap();
    w.demolish_building(id);
    assert_eq!(w.ruins()[0].stage, STAGE_RUBBLE_0);
    assert_eq!(w.ruins()[0].until, u64::from(STAGE_0_TICKS));
    // Ровно до перехода стадия прежняя.
    for _ in 0..STAGE_0_TICKS {
        w.step(&[]);
    }
    assert_eq!(
        w.ruins()[0].stage,
        STAGE_RUBBLE_0,
        "тик 600 ещё не наступил"
    );
    w.step(&[]);
    assert_eq!(w.ruins()[0].stage, STAGE_RUBBLE_1, "DeathStage1 сработал");
    assert_eq!(
        w.ruins()[0].until,
        u64::from(STAGE_0_TICKS + STAGE_1_TICKS),
        "вторая стадия отмеряется от перехода"
    );
    // Владелец и позиция руины — покойника: клиенту рисовать обломки.
    assert_eq!(w.ruins()[0].owner, 0);
    assert_eq!(w.ruins()[0].pos(), half_cell_center(20, 20));
}

/// На руине НЕЛЬЗЯ строить: `_misc_CanPlaceBuilding` проверяет тег коллизии
/// (misc.script:4971-4981), а его руина держит все 60 с.
#[test]
fn nothing_can_be_built_on_a_fresh_ruin() {
    let mut w = world();
    let id = w.place_building(0, HALL, half_cell_center(20, 20)).unwrap();
    w.demolish_building(id);
    assert_eq!(
        w.place_building(0, HALL, half_cell_center(20, 20)),
        Err(PlaceError::Blocked),
        "на свежей руине место занято"
    );
    for _ in 0..=(STAGE_0_TICKS + STAGE_1_TICKS) {
        w.step(&[]);
    }
    assert!(w.ruins().is_empty());
    w.place_building(0, HALL, half_cell_center(20, 20))
        .expect("после DeathStage2 место свободно");
}

/// Стена — особый случай: коллизия снимается в тик смерти
/// (`SetGameObjectMyCollisionDetection(False)`, ontagstates.inc:320), поэтому
/// дыра проходима сразу и застроить её можно тем же тиком.
#[test]
fn wall_leaves_no_ruin_at_all() {
    let mut w = world();
    let id = w.place_building(0, WALL, half_cell_center(20, 20)).unwrap();
    w.demolish_building(id);
    assert!(w.ruins().is_empty(), "у стены руины нет");
    assert_eq!(w.map.occupancy_half(20, 20), 0);
    w.place_building(0, WALL, half_cell_center(20, 20))
        .expect("дыру в стене можно заложить сразу");
}

/// Юнит НЕ входит в свежие руины: занятость даёт тег `building` (80), а его
/// читают и flow field, и запрет входа в полуклетку. Приказ «идти в центр
/// покойника» упирается в обломки и доигрывается только после `DeathStage2`.
#[test]
fn units_do_not_walk_into_a_fresh_ruin() {
    let mut w = world();
    let id = w.place_building(0, HALL, half_cell_center(40, 40)).unwrap();
    let unit = w.spawn(0, sim::scenario::CLASS_PIKEMAN, Map::tile_center(14, 20));
    w.demolish_building(id);
    let goal = half_cell_center(40, 40);
    assert!(w.map.blocked_at(goal), "руина держит центр непроходимым");
    w.step(&[Command::Move {
        units: vec![unit],
        goal,
        attack: false,
        dir: V2::ZERO,
    }]);
    for _ in 0..300 {
        w.step(&[]);
    }
    let u = w.unit(unit).expect("юнит жив");
    assert!(
        !w.map.blocked_at(u.pos),
        "юнит не имеет права стоять внутри руины: ({}, {})",
        u.pos.x,
        u.pos.y
    );
    assert!(
        (u.pos - goal).len() > Fx::ONE,
        "в центр руины он войти не может, d = {}",
        (u.pos - goal).len()
    );
    // Руина истекла — те же клетки свободны, и приказ доигрывается.
    for _ in 0..=(STAGE_0_TICKS + STAGE_1_TICKS) {
        w.step(&[]);
    }
    assert!(w.ruins().is_empty());
    assert!(!w.map.blocked_at(goal));
    for _ in 0..600 {
        w.step(&[]);
    }
    let u = w.unit(unit).expect("юнит жив");
    assert!(
        matches!(u.order, Order::Move { arrived: true, .. }),
        "после исчезновения руины юнит обязан дойти: {:?}",
        u.order
    );
}

/// Руины — полноценное состояние: они едут в снапшоте и в state-hash, а
/// `load(save(w))` шагает бит-в-бит так же (инвариант снапшота).
#[test]
fn ruins_are_part_of_the_snapshot_and_hash() {
    let mut a = world();
    let id = a.place_building(0, HALL, half_cell_center(20, 20)).unwrap();
    let alive = state_hash(&a);
    a.demolish_building(id);
    assert_ne!(state_hash(&a), alive, "свежая руина обязана менять хэш");
    let mut b = load(&save(&a).unwrap()).unwrap();
    assert_eq!(b.ruins(), a.ruins());
    for _ in 0..(STAGE_0_TICKS + 5) {
        a.step(&[]);
        b.step(&[]);
    }
    assert_eq!(state_hash(&a), state_hash(&b));
    assert_eq!(a.ruins()[0].stage, STAGE_RUBBLE_1);
}
