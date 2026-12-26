//! Здания в ядре (M4): футпринт по полутайлам, валидация постановки,
//! влияние на проходимость и обход, разрушение, снапшот и state-hash.

use sim::building::{half_cell_center, half_cell_of, tile_of_half, CLEARANCE_DEFAULT};
use sim::ruins::{STAGE_0_TICKS, STAGE_1_TICKS};
use sim::scenario::{self, CLASS_PIKEMAN};
use sim::snapshot::{load, save, state_hash};
use sim::{BuildingClass, Command, Footprint, Fx, Map, Order, PlaceError, World, V2};

/// Мельница eurmil.prop:46-52 — ромб 5×5 полутайлов (2.5×2.5 тайла).
fn mill_mask() -> Vec<String> {
    ["00100", "01110", "11111", "01110", "00100"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

fn classes() -> Vec<BuildingClass> {
    let mut mill = BuildingClass::simple("mill", 20_000, Footprint::from_mask(&mill_mask()));
    mill.price = [0, 30, 150, 0, 0, 0]; // unit.script:2144
    let mut hut = BuildingClass::simple("hut", 100, Footprint::rect(2, 2));
    hut.clearance = 0; // «плотный» класс для тестов упаковки
    vec![hut, mill]
}

const CLASS_HUT: u16 = 0;
const CLASS_MILL: u16 = 1;

fn world() -> World {
    World::new(7, Map::open(32, 32), scenario::m1_classes()).with_building_classes(classes())
}

/// Прогнать мир, пока не истекут обе стадии руин достроенного здания
/// (`DeathStage1` + `DeathStage2`, 30 + 30 с = 1200 тиков; см. `sim::ruins`
/// и tests/ruins.rs, где сроки проверяются поимённо).
fn run_out_ruins(w: &mut World) {
    for _ in 0..=(STAGE_0_TICKS + STAGE_1_TICKS) {
        if w.ruins().is_empty() {
            return;
        }
        w.step(&[]);
    }
    assert!(w.ruins().is_empty(), "руины обязаны истечь");
}

/// Снап якоря — как в оригинале: `floor(2*p)`, центр клетки `k/2+0.25`
/// (gui/menu.inc/onmousedown.inc:244-247).
#[test]
fn anchor_snaps_to_half_tile_center() {
    let mut w = world();
    // 5.3 и 5.9 лежат в одной полутайловой клетке (10) — якорь один и тот же
    let a = w
        .place_building(
            0,
            CLASS_HUT,
            V2::new(Fx::from_num(53) / 10, Fx::from_num(53) / 10),
        )
        .expect("постановка 5.3");
    let anchor = w.building(a).unwrap().anchor;
    assert_eq!(anchor, (10, 10));
    assert_eq!(w.building(a).unwrap().pos(), half_cell_center(10, 10));
    w.demolish_building(a);
    // Место освобождает не смерть, а `DeathStage2` (N-R1-d): пока руина жива,
    // соседнюю клетку не занять — ждём полный срок.
    run_out_ruins(&mut w);
    let b = w
        .place_building(
            0,
            CLASS_HUT,
            V2::new(Fx::from_num(59) / 10, Fx::from_num(53) / 10),
        )
        .expect("постановка 5.9");
    assert_eq!(w.building(b).unwrap().anchor, (11, 10));
    assert_eq!(half_cell_of(half_cell_center(11, 10)), (11, 10));
}

/// Футпринт занимает тайлы: тайл считается занятым, если накрыт хотя бы
/// одним полутайлом. Ромб 5×5 с якорем в (20,20) кроет полутайлы 18..22.
/// Освобождаются клетки не в тик смерти, а по истечении руины (N-R1-d).
#[test]
fn footprint_blocks_tiles_and_frees_them_when_the_ruin_expires() {
    let mut w = world();
    let id = w
        .place_building(0, CLASS_MILL, half_cell_center(20, 20))
        .expect("мельница встаёт в чистом поле");
    // полутайлы 18..22 по обеим осям -> тайлы 9..11
    for t in 9..=11 {
        assert!(w.map.is_blocked(t, 10), "тайл ({t}, 10) обязан быть занят");
    }
    assert!(!w.map.is_blocked(8, 10), "соседний тайл трогать нельзя");
    assert_eq!(w.map.occupancy(10, 10), 1);
    // рельеф под зданием остаётся чистым — занятость это отдельный слой
    assert!(!w.map.is_terrain_blocked(10, 10));

    w.demolish_building(id);
    assert_eq!(w.buildings_alive(), 0);
    // Смерть НЕ освобождает клетки: на них лежит руина (N-R1-d).
    assert!(w.map.is_blocked(10, 10), "свежая руина держит тайл");
    run_out_ruins(&mut w);
    for t in 9..=11 {
        assert!(
            !w.map.is_blocked(t, 10),
            "после истечения руины тайл обязан освободиться"
        );
    }
    assert_eq!(w.map.occupancy(10, 10), 0);
}

/// Пересечение футпринтов и запас вокруг: `_misc_CanPlaceBuilding`
/// (misc.script:4946-4981) отказывает без частичных эффектов.
#[test]
fn overlap_and_clearance_are_rejected() {
    let mut w = world();
    w.place_building(0, CLASS_HUT, half_cell_center(10, 10))
        .expect("первая хижина");
    // ровно поверх
    assert_eq!(
        w.place_building(1, CLASS_HUT, half_cell_center(10, 10)),
        Err(PlaceError::Blocked)
    );
    // вплотную (clearance = 0 у хижины) — можно
    w.place_building(1, CLASS_HUT, half_cell_center(12, 10))
        .expect("вплотную при нулевом запасе");
    // а мельница с запасом CLEARANCE_DEFAULT рядом уже не встанет
    assert_eq!(CLEARANCE_DEFAULT, 2);
    assert_eq!(
        w.place_building(0, CLASS_MILL, half_cell_center(16, 10)),
        Err(PlaceError::Blocked)
    );
    assert_eq!(w.buildings_alive(), 2, "отказ не создаёт зданий");
}

/// Выход за карту и неизвестный класс.
#[test]
fn out_of_map_and_bad_class() {
    let mut w = world();
    assert_eq!(
        w.place_building(0, CLASS_MILL, half_cell_center(0, 0)),
        Err(PlaceError::OutOfMap),
        "ромб вылезает левее карты"
    );
    assert_eq!(
        w.place_building(0, 99, half_cell_center(10, 10)),
        Err(PlaceError::BadClass)
    );
}

/// Рельеф под футпринтом (проходимость карты) запрещает постройку.
#[test]
fn blocked_terrain_rejects_placement() {
    let mut w = world();
    w.map.set_blocked(5, 5, true);
    assert_eq!(
        w.place_building(0, CLASS_HUT, half_cell_center(10, 10)),
        Err(PlaceError::Blocked)
    );
    // рядом, но вне рельефа и вне клеток — можно
    w.place_building(0, CLASS_HUT, half_cell_center(20, 20))
        .expect("чистое место");
}

/// Тело юнита в клетке футпринта запрещает постройку
/// (misc.script:5039-5058, unitRad = 0.26).
#[test]
fn unit_in_footprint_rejects_placement() {
    let mut w = world();
    let pos = half_cell_center(10, 10);
    w.spawn(0, CLASS_PIKEMAN, pos);
    assert_eq!(
        w.place_building(0, CLASS_HUT, pos),
        Err(PlaceError::Blocked)
    );
}

/// Command::PlaceBuilding списывает цену; нехватка ресурсов и отказ
/// валидации не оставляют следов.
#[test]
fn command_pays_price_and_is_all_or_nothing() {
    let mut w = world();
    w.set_resources(0, [0, 100, 200, 0, 0, 0]);
    w.step(&[Command::PlaceBuilding {
        owner: 0,
        class: CLASS_MILL,
        pos: half_cell_center(20, 20),
    }]);
    assert_eq!(w.buildings_alive(), 1);
    assert_eq!(
        w.resources(0),
        [0, 70, 50, 0, 0, 0],
        "списана цена мельницы"
    );

    // вторая мельница: ресурсов не хватает — ни здания, ни списания
    w.step(&[Command::PlaceBuilding {
        owner: 0,
        class: CLASS_MILL,
        pos: half_cell_center(40, 40),
    }]);
    assert_eq!(w.buildings_alive(), 1);
    assert_eq!(w.resources(0), [0, 70, 50, 0, 0, 0]);

    // отказ валидации (поверх своей же мельницы) тоже без списания
    w.set_resources(0, [0, 100, 200, 0, 0, 0]);
    w.step(&[Command::PlaceBuilding {
        owner: 0,
        class: CLASS_MILL,
        pos: half_cell_center(20, 20),
    }]);
    assert_eq!(w.buildings_alive(), 1);
    assert_eq!(w.resources(0), [0, 100, 200, 0, 0, 0]);
}

/// `can_place_building` обязана отвечать ровно то, что сделает команда:
/// по ней клиент рисует превью «можно/нельзя», и расхождение показало бы
/// игроку разрешение там, где команда молча отвалится.
#[test]
fn can_place_building_matches_the_command() {
    let mill = half_cell_center(20, 20);
    let cases: Vec<(&str, u16, V2, [i64; 6])> = vec![
        (
            "чистое поле и деньги есть",
            CLASS_MILL,
            mill,
            [0, 100, 200, 0, 0, 0],
        ),
        ("денег нет", CLASS_MILL, mill, [0, 0, 0, 0, 0, 0]),
        (
            "не хватает одного ресурса",
            CLASS_MILL,
            mill,
            [0, 100, 149, 0, 0, 0],
        ),
        ("класса нет", 99, mill, [0, 100, 200, 0, 0, 0]),
        (
            "ромб вылезает за карту",
            CLASS_MILL,
            half_cell_center(0, 0),
            [0, 100, 200, 0, 0, 0],
        ),
    ];
    for (name, class, pos, res) in cases {
        let mut w = world();
        w.set_resources(0, res);
        let verdict = w.can_place_building(0, class, pos);
        w.step(&[Command::PlaceBuilding {
            owner: 0,
            class,
            pos,
        }]);
        assert_eq!(
            verdict.is_ok(),
            w.buildings_alive() == 1,
            "{name}: вердикт {verdict:?}, зданий {}",
            w.buildings_alive()
        );
    }

    // Причина отказа различима: пустая казна — это NoResources, а не Blocked.
    let mut w = world();
    w.set_resources(0, [0, 0, 0, 0, 0, 0]);
    assert_eq!(
        w.can_place_building(0, CLASS_MILL, mill),
        Err(PlaceError::NoResources)
    );

    // Тело юнита в клетке маски: место, а не деньги.
    let mut w = world();
    w.set_resources(0, [0, 100, 200, 0, 0, 0]);
    w.spawn(0, CLASS_PIKEMAN, mill);
    assert_eq!(
        w.can_place_building(0, CLASS_MILL, mill),
        Err(PlaceError::Blocked)
    );

    // Чужое здание на месте — тоже Blocked, и вердикт не создаёт эффектов.
    let mut w = world();
    w.set_resources(0, [0, 100, 200, 0, 0, 0]);
    w.place_building(1, CLASS_HUT, mill).unwrap();
    assert_eq!(
        w.can_place_building(0, CLASS_MILL, mill),
        Err(PlaceError::Blocked)
    );
    assert_eq!(w.buildings_alive(), 1);
    assert_eq!(w.resources(0), [0, 100, 200, 0, 0, 0]);
}

/// Урон и разрушение: hp<=0 сносит здание и освобождает клетки.
#[test]
fn damage_destroys_and_frees_tiles() {
    let mut w = world();
    let id = w
        .place_building(0, CLASS_HUT, half_cell_center(10, 10))
        .unwrap();
    w.damage_building(id, 40);
    assert_eq!(w.building(id).unwrap().hp, 60);
    assert!(w.map.is_blocked(5, 5));
    w.damage_building(id, 60);
    assert!(w.building(id).is_none(), "здание обязано быть снесено");
    assert!(w.map.is_blocked(5, 5), "клетки держит руина (N-R1-d)");
    run_out_ruins(&mut w);
    assert!(!w.map.is_blocked(5, 5));
    // слот переиспользуется с новым generation — старый id больше не валиден
    let again = w
        .place_building(1, CLASS_HUT, half_cell_center(10, 10))
        .unwrap();
    assert_eq!(again.index, id.index);
    assert_ne!(again.generation, id.generation);
    assert!(w.building(id).is_none());
}

/// Юниты обходят здание: flow field видит занятые тайлы (кэш полей
/// сбрасывается при постановке — иначе юниты шли бы сквозь стену).
#[test]
fn units_walk_around_a_building() {
    let mut w =
        World::new(3, Map::open(32, 32), scenario::m1_classes()).with_building_classes(vec![
            BuildingClass::simple(
                "wall",
                1000,
                // стенка 2×24 полутайла = 1×12 тайлов поперёк пути
                Footprint::rect(2, 24),
            ),
        ]);
    let id = w.place_building(0, 0, half_cell_center(32, 32)).unwrap();
    assert!(w.map.is_blocked(16, 16), "стенка обязана перекрыть тайлы");

    let unit = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(8, 16));
    let goal = Map::tile_center(24, 16);
    w.step(&[Command::Move {
        units: vec![unit],
        goal,
        attack: false,
        dir: V2::ZERO,
    }]);
    for _ in 0..900 {
        w.step(&[]);
    }
    let u = w.unit(unit).expect("юнит жив");
    assert!(
        matches!(u.order, Order::Move { arrived: true, .. }),
        "юнит обязан дойти в обход: order = {:?}, pos = ({}, {})",
        u.order,
        u.pos.x,
        u.pos.y
    );
    let (tx, ty) = Map::tile_of(u.pos);
    assert!(!w.map.is_blocked(tx, ty), "юнит не должен стоять в здании");
    assert!(
        u.pos.x > Fx::from_num(20),
        "юнит обязан оказаться за стеной"
    );

    // после сноса проход открывается — но лишь когда истечёт руина (N-R1-d)
    w.demolish_building(id);
    assert!(w.map.is_blocked(16, 16), "руина держит стенку непроходимой");
    run_out_ruins(&mut w);
    assert!(!w.map.is_blocked(16, 16));
}

/// Здания и слой занятости — часть снапшота и state-hash; load(save(w))
/// шагает так же (инвариант снапшота).
#[test]
fn buildings_in_snapshot_and_hash() {
    let mut a = world();
    let b = world();
    assert_eq!(state_hash(&a), state_hash(&b));
    a.place_building(0, CLASS_MILL, half_cell_center(20, 20))
        .unwrap();
    assert_ne!(
        state_hash(&a),
        state_hash(&b),
        "здание обязано менять state-hash"
    );

    let mut restored = load(&save(&a).unwrap()).unwrap();
    assert_eq!(state_hash(&restored), state_hash(&a));
    assert_eq!(restored.buildings_alive(), 1);
    assert!(
        restored.map.is_blocked(10, 10),
        "занятость пережила снапшот"
    );

    // шаг после восстановления совпадает бит-в-бит
    let mut original = a.clone();
    let cmds = [Command::Spawn {
        owner: 0,
        class: CLASS_PIKEMAN,
        pos: Map::tile_center(2, 2),
    }];
    original.step(&cmds);
    restored.step(&cmds);
    assert_eq!(state_hash(&original), state_hash(&restored));
}

/// Полутайловая арифметика согласована с тайловой сеткой ядра.
#[test]
fn half_tile_grid_matches_tiles() {
    for k in 0..16 {
        let c = half_cell_center(k, 0);
        let (tx, _) = Map::tile_of(c);
        assert_eq!(tile_of_half(k, 0).0, tx);
    }
}

/// Расстановка в ПЕСОЧНИЦЕ редактора БЕСПЛАТНА, в партии — платная.
///
/// В оригинале объект палитры рождается через `WriteNew`
/// (`gui/menu.inc/onmousemove.inc:81-133`), а `_unit_CanApplyCostByID` /
/// `ApplyCost` в этой ветке не зовутся вовсе — ни у юнита, ни у здания
/// (спека `docs/spec/editor-parity.md` §5, §10 п. 10). Флаг живёт в [`World`],
/// поэтому он же попадает в снапшот и в state-hash.
#[test]
fn sandbox_placement_is_free() {
    let cmds = vec![
        Command::PlaceBuilding {
            owner: 0,
            class: CLASS_MILL,
            pos: V2::new(Fx::from_num(10), Fx::from_num(10)),
        },
        Command::Spawn {
            owner: 0,
            class: CLASS_PIKEMAN,
            pos: V2::new(Fx::from_num(20), Fx::from_num(20)),
        },
    ];
    let start = [1_000i64; sim::NUM_RESOURCES];

    // Партия: цена мельницы (30 дерева, 150 камня) списана.
    let mut game = world();
    game.set_resources(0, start);
    assert!(!game.is_sandbox());
    game.step(&cmds);
    assert_eq!(game.resources(0)[1], 970, "дерево за мельницу списано");
    assert_eq!(game.resources(0)[2], 850, "камень за мельницу списан");

    // Песочница: те же команды не тронули ни один ресурс.
    let mut sand = world();
    sand.set_resources(0, start);
    sand.set_sandbox(true);
    assert!(sand.is_sandbox());
    sand.step(&cmds);
    assert_eq!(sand.resources(0), start, "песочница не списывает ничего");
    assert_eq!(
        sand.buildings.iter().filter(|b| b.alive).count(),
        1,
        "здание всё равно поставлено"
    );
    assert_eq!(
        sand.units.iter().filter(|u| u.alive).count(),
        1,
        "юнит всё равно создан"
    );

    // Флаг — часть состояния: он переживает снапшот и меняет state-hash.
    let bytes = save(&sand).expect("снапшот");
    let back = load(&bytes).expect("загрузка");
    assert!(back.is_sandbox());
    let mut plain = world();
    plain.set_resources(0, start);
    plain.set_sandbox(false);
    let mut flagged = world();
    flagged.set_resources(0, start);
    flagged.set_sandbox(true);
    assert_ne!(
        state_hash(&plain),
        state_hash(&flagged),
        "флаг песочницы обязан входить в state-hash"
    );
}
