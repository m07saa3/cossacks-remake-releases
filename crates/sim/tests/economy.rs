//! Добыча ресурсов (M4): ходка «к ресурсу → удары → на склад → сдача»,
//! истощение объектов, лимит добытчиков, снапшот и детерминизм.

use sim::building::half_cell_center;
use sim::economy::RES_FOOD;
use sim::economy::{
    self, GatherPhase, HITS_NEEDED, HIT_TICKS, MAX_GATHERERS, PORTION, RES_STONE, RES_WOOD,
    STONE_HITS,
};
use sim::snapshot::{load, save, state_hash};
use sim::{BuildingClass, Command, Footprint, Fx, Map, Order, World, NUM_RESOURCES, V2};

/// Крестьянин: статы peaaus (unit.script:1191-1201) — нам важны скорость и
/// радиус; класс берём из m1-четвёрки, чтобы тест не зависел от units.ron.
const CLASS_PEASANT: u16 = sim::scenario::CLASS_PIKEMAN;

/// Склад eursto: принимает дерево и камень (unit.script:2205-2209).
fn store_class() -> BuildingClass {
    let mut c = BuildingClass::simple("eursto", 10_000, Footprint::rect(2, 2));
    c.resource_base[RES_WOOD as usize] = true;
    c.resource_base[RES_STONE as usize] = true;
    c.clearance = 0;
    c
}

fn world() -> World {
    World::new(11, Map::open(48, 48), sim::scenario::m1_classes())
        .with_building_classes(vec![store_class()])
}

/// Полная ходка за деревом: 14 ударов (dmscript.global:800), сдача 28 wood
/// (dmscript.global:804), запас дерева убывает ровно на число ударов.
#[test]
fn full_wood_trip_delivers_portion() {
    let mut w = world();
    // склад в (10,10) тайлах, дерево рядом
    w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let node = w.spawn_resource_node(RES_WOOD, Map::tile_center(14, 10), 1000);
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(13, 10));

    w.step(&[Command::Gather {
        units: vec![p],
        node,
    }]);
    assert!(matches!(
        w.unit(p).unwrap().order,
        Order::Gather {
            phase: GatherPhase::ToNode,
            ..
        }
    ));

    // Ходка укладывается с запасом: 14 ударов × 11 тиков + дорога.
    let mut delivered = 0i64;
    for _ in 0..1200 {
        w.step(&[]);
        delivered = w.resources(0)[RES_WOOD as usize];
        if delivered > 0 {
            break;
        }
    }
    assert_eq!(
        delivered, PORTION[RES_WOOD as usize],
        "сдача обязана начислить ровно порцию"
    );
    let left = w.node(node).unwrap().hits;
    assert_eq!(
        1000 - left,
        i64::from(HITS_NEEDED[RES_WOOD as usize]),
        "запас дерева убывает по удару за удар"
    );
    // после сдачи крестьянин возвращается к дереву с ПУСТЫМИ РУКАМИ
    // (`restype := none; resamount := 0`, unit.script:9712-9713)
    assert!(matches!(
        w.unit(p).unwrap().order,
        Order::Gather {
            phase: GatherPhase::ToNode,
            ..
        }
    ));
    assert_eq!(w.unit(p).unwrap().carry, sim::Carry::NONE);
}

/// Темп ударов — HIT_TICKS: за N тиков стояния у ресурса ровно N/период+1
/// ударов (первый удар — сразу, cooldown стартует с нуля).
#[test]
fn hit_tempo_matches_animation_period() {
    let mut w = world();
    w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let node = w.spawn_resource_node(RES_WOOD, Map::tile_center(20, 20), 1000);
    // ставим крестьянина вплотную — дорога не мешает
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(20, 20));
    w.step(&[Command::Gather {
        units: vec![p],
        node,
    }]);
    let period = i64::from(HIT_TICKS[RES_WOOD as usize]);
    // 5 периодов
    for _ in 0..(5 * period) {
        w.step(&[]);
    }
    let spent = 1000 - w.node(node).unwrap().hits;
    assert_eq!(spent, 6, "1 удар на старте + 5 по периоду, период {period}");
}

/// Срубленное дерево становится ПНЁМ и остаётся целью: объект не
/// уничтожается, из решётки не выходит, работников не разгоняет
/// (`env/env.inc/ontagstates.inc:50-78`, спека §3.7 — провизорное решение
/// владельца «копировать по коду»). Следующий удар уводит запас в минус:
/// смерть срабатывает по строгому `= 0` (onaclanimationreachedwork.inc:34).
#[test]
fn depleted_tree_becomes_a_stump_and_stays_a_target() {
    let mut w = world();
    w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let small = w.spawn_resource_node(RES_WOOD, Map::tile_center(20, 20), 3);
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(20, 20));
    w.step(&[Command::Gather {
        units: vec![p],
        node: small,
    }]);
    for _ in 0..60 {
        w.step(&[]);
    }
    let n = w.node(small).expect("пень жив");
    assert!(n.stump, "дерево на нуле обязано стать пнём");
    assert!(
        n.hits < 0,
        "пень бьётся дальше, запас уходит в минус: {}",
        n.hits
    );
    assert_eq!(w.nodes_alive(), 1);
    match w.unit(p).unwrap().order {
        Order::Gather { node, .. } => assert_eq!(node, small, "крестьянин остался на пне"),
        other => panic!("ожидался Gather, получено {other:?}"),
    }
}

/// Приказ добычи НЕ несёт цели (`itrghnd = 0`, unit.script:5546): в нём точка
/// и вид ресурса. Кликнутое дерево, снесённое до подхода, приказа не ломает —
/// крестьяне займутся соседними в радиусе 6 (спека §8 п. 5).
#[test]
fn order_keeps_the_point_not_the_target() {
    let mut w = world();
    w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let clicked = w.spawn_resource_node(RES_WOOD, Map::tile_center(30, 20), 1000);
    let neighbour = w.spawn_resource_node(RES_WOOD, Map::tile_center(31, 20), 1000);
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(14, 20));
    w.step(&[Command::Gather {
        units: vec![p],
        node: clicked,
    }]);
    // Дерево исчезает (в оригинале — под фундаментом, player.script:1543).
    w.remove_node(clicked);
    for _ in 0..600 {
        w.step(&[]);
    }
    match w.unit(p).unwrap().order {
        Order::Gather { node, .. } => assert_eq!(node, neighbour, "перешёл на соседнее дерево"),
        other => panic!("приказ обязан выжить, получено {other:?}"),
    }
}

/// Добывать нечего — приказ снимается ТЕМ ЖЕ ТИКОМ: ветка `gainres` после
/// двух пустых поисков зовёт `_unit_TryExtractResource(hnd, 0)`
/// (miscext.script:292-303), а та с нулевой целью уходит в `targetnotvalid`
/// (unit.script:9886-9893). И снимает она ВСЮ очередь (`_unit_ClearOrders`,
/// `:9892`), а не подтягивает следующий приказ.
#[test]
fn empty_search_cancels_the_whole_queue_at_once() {
    let mut w = world();
    w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let node = w.spawn_resource_node(RES_WOOD, Map::tile_center(20, 20), 1000);
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(16, 20));
    // Два явных будущих Gather после Move. В M4-worker-stop новый Shift
    // Gather заменяет уже активный сбор; будущие слоты остаются очередью.
    w.step(&[
        Command::Move {
            units: vec![p],
            goal: Map::tile_center(19, 20),
            attack: false,
            dir: V2::ZERO,
        },
        Command::Enqueue {
            units: vec![p],
            order: sim::command::OrderRequest::Gather { node },
        },
        Command::Enqueue {
            units: vec![p],
            order: sim::command::OrderRequest::Gather { node },
        },
    ]);
    for _ in 0..300 {
        if matches!(w.unit(p).unwrap().order, Order::Gather { .. }) {
            break;
        }
        w.step(&[]);
    }
    assert!(matches!(w.unit(p).unwrap().order, Order::Gather { .. }));
    assert!(!w.unit(p).unwrap().queue.is_empty(), "очередь набрана");
    w.remove_node(node);
    w.step(&[]);
    assert_eq!(
        w.unit(p).unwrap().order,
        Order::Idle,
        "приказ снимается тем же тиком"
    );
    assert!(
        w.unit(p).unwrap().queue.is_empty(),
        "и очередь очищена целиком"
    );
}

/// Лишний у занятого дерева НЕ ждёт 59 с столбом: пере-поиск каждый тик
/// уводит его к соседнему (unit.script:9819-9845). Таймаут `standtime > 59` с
/// (`:9831`) остаётся для случая «соседей нет вовсе», а он в живой партии
/// разбирается раньше — см. долг в docs/design/m4-economy.md §8.7 п. 6.
#[test]
fn crowded_target_pushes_the_extra_peasant_to_a_neighbour() {
    let mut w = world();
    w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let a = w.spawn_resource_node(RES_WOOD, Map::tile_center(20, 20), 1_000_000);
    let b = w.spawn_resource_node(RES_WOOD, Map::tile_center(21, 20), 1_000_000);
    let peasants: Vec<_> = (0..3)
        .map(|_| w.spawn(0, CLASS_PEASANT, Map::tile_center(20, 20)))
        .collect();
    // Приказ по дереву A — все трое; на A мест два, третий обязан уйти на B.
    w.step(&[Command::Gather {
        units: peasants.clone(),
        node: a,
    }]);
    for _ in 0..200 {
        w.step(&[]);
    }
    assert!(
        w.node(b).unwrap().hits < 1_000_000,
        "соседнее дерево обязано пойти в работу"
    );
    for p in &peasants {
        assert!(
            matches!(w.unit(*p).unwrap().order, Order::Gather { .. }),
            "и никто не остался без приказа"
        );
    }
}

/// Распределение по роще (спека §8 п. 4): восемь крестьян по ОДНОМУ приказу
/// расходятся по деревьям сами — на одном дереве не больше `maxatt = 2`
/// (dmscript.global:224), задействовано не меньше четырёх деревьев, и ни один
/// не остался без приказа.
#[test]
fn peasants_spread_over_the_grove() {
    let mut w = world();
    w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    // Роща из восьми деревьев с шагом 1.2 тайла (замер штампов, спека §3.11).
    let step = Fx::from_num(12) / 10;
    let nodes: Vec<_> = (0..8)
        .map(|k| {
            let pos = V2::new(
                Fx::from_num(26) + step * Fx::from_num(k % 4),
                Fx::from_num(20) + step * Fx::from_num(k / 4),
            );
            w.spawn_resource_node(RES_WOOD, pos, 100_000)
        })
        .collect();
    let peasants: Vec<_> = (0..8)
        .map(|k| w.spawn(0, CLASS_PEASANT, Map::tile_center(18 + k % 2, 18 + k / 2)))
        .collect();
    // ОДИН приказ на всех, по среднему дереву рощи.
    w.step(&[Command::Gather {
        units: peasants.clone(),
        node: nodes[1],
    }]);
    for _ in 0..400 {
        w.step(&[]);
    }
    let mut hitting = vec![0u32; w.nodes.len()];
    let mut attached = vec![0u32; w.nodes.len()];
    for p in &peasants {
        match w.unit(*p).unwrap().order {
            Order::Gather {
                node, hitting: h, ..
            } => {
                if let Some(i) = w.node(node).map(|_| node.index as usize) {
                    attached[i] += 1;
                    if h {
                        hitting[i] += 1;
                    }
                }
            }
            other => panic!("крестьянин потерял приказ: {other:?}"),
        }
    }
    let cap = u32::from(MAX_GATHERERS[RES_WOOD as usize]);
    for (i, n) in hitting.iter().enumerate() {
        assert!(*n <= cap, "на дереве {i} бьют {n} при потолке {cap}");
    }
    let used = attached.iter().filter(|n| **n > 0).count();
    assert!(
        used >= 4,
        "роща обязана разойтись: занято деревьев {used}, приписано {attached:?}"
    );
    // И это не «разбежались и стоят»: ходка доходит до склада (дорога до него
    // 16 тайлов, поэтому меряем позже спредa).
    for _ in 0..1200 {
        w.step(&[]);
    }
    assert!(
        w.resources(0)[RES_WOOD as usize] > 0,
        "дерево обязано доехать до склада"
    );
}

/// Камень не кончается (env/env.inc/initial.inc:94-97).
#[test]
fn stone_is_practically_infinite() {
    let mut w = world();
    w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let node = w.spawn_resource_node(RES_STONE, Map::tile_center(20, 20), STONE_HITS);
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(20, 20));
    w.step(&[Command::Gather {
        units: vec![p],
        node,
    }]);
    for _ in 0..200 {
        w.step(&[]);
    }
    assert!(w.node(node).is_some());
    assert!(w.node(node).unwrap().hits > STONE_HITS - 100);
}

/// Лимит одновременных добытчиков: дерево держит двоих (dmscript.global:224).
#[test]
fn gatherer_limit_per_node() {
    let mut w = world();
    w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let node = w.spawn_resource_node(RES_WOOD, Map::tile_center(20, 20), 100_000);
    let peasants: Vec<_> = (0..4)
        .map(|k| w.spawn(0, CLASS_PEASANT, Map::tile_center(20, 20 + k)))
        .collect();
    w.step(&[Command::Gather {
        units: peasants.clone(),
        node,
    }]);
    let period = i64::from(HIT_TICKS[RES_WOOD as usize]);
    for _ in 0..(10 * period) {
        w.step(&[]);
    }
    let spent = 100_000 - w.node(node).unwrap().hits;
    let cap = i64::from(MAX_GATHERERS[RES_WOOD as usize]);
    assert_eq!(cap, 2);
    assert!(
        spent <= cap * 11 + 2,
        "не больше двух добытчиков одновременно: ударов {spent}"
    );
    assert!(spent >= 11, "двое обязаны работать: ударов {spent}");
}

/// Склада нет: `_unit_DoReturnToStorehouse` возвращает 0 →
/// `_unit_CheckReturnToStorehouse` даёт `notavailable` (unit.script:9662-9663)
/// → `targetnotvalid` снимает приказ целиком (`:9889-9894`). Крестьянин
/// набивает ношу, встаёт и остаётся без приказа; игроку не начислено ничего.
///
/// Ноша у нас живёт В ПРИКАЗЕ, поэтому со снятием приказа она теряется — у
/// оригинала `resamount` на юните и переживает снятие
/// (долг, docs/design/m4-economy.md §8.7 п. 5).
#[test]
fn no_storehouse_cancels_the_order() {
    let mut w = world();
    let node = w.spawn_resource_node(RES_WOOD, Map::tile_center(20, 20), 1000);
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(20, 20));
    w.step(&[Command::Gather {
        units: vec![p],
        node,
    }]);
    // Пока ноша не полна, приказ живёт: склад ищется только с полной ношей.
    for _ in 0..100 {
        w.step(&[]);
    }
    assert!(matches!(
        w.unit(p).unwrap().order,
        Order::Gather {
            phase: GatherPhase::ToNode,
            ..
        }
    ));
    for _ in 0..500 {
        w.step(&[]);
    }
    assert_eq!(w.resources(0), [0; NUM_RESOURCES]);
    assert_eq!(w.unit(p).unwrap().order, Order::Idle, "приказ снят");
    let spent = 1000 - w.node(node).unwrap().hits;
    assert_eq!(
        spent,
        i64::from(HITS_NEEDED[RES_WOOD as usize]),
        "успел набить ровно ношу и встал"
    );
}

/// Склад выбирается ближайший из принимающих этот ресурс
/// (`_unit_GetNearestStorehouse`, unit.script:9574-9604); склад, не
/// принимающий вид ресурса, игнорируется.
#[test]
fn nearest_matching_store_is_chosen() {
    let mut only_food = store_class();
    only_food.sid = "mill".into();
    only_food.resource_base = [true, false, false, false, false, false];
    let mut w = World::new(11, Map::open(48, 48), sim::scenario::m1_classes())
        .with_building_classes(vec![store_class(), only_food]);
    // мельница ближе, но дерево не принимает
    w.place_building(0, 1, Map::tile_center(21, 20)).unwrap();
    w.place_building(0, 0, Map::tile_center(28, 20)).unwrap();
    let node = w.spawn_resource_node(RES_WOOD, Map::tile_center(20, 20), 1000);
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(20, 20));
    w.step(&[Command::Gather {
        units: vec![p],
        node,
    }]);
    let mut got = 0;
    for _ in 0..1500 {
        w.step(&[]);
        got = w.resources(0)[RES_WOOD as usize];
        if got > 0 {
            break;
        }
    }
    assert_eq!(got, PORTION[RES_WOOD as usize], "сдал на подходящий склад");
}

/// Радиусы взяты из скриптов: дерево 40 px, камень 50 px, еда 80 px
/// (dmscript.global:680-682), сдача — sqrt(0.5) (unit.script:9704).
#[test]
fn radii_match_original_constants() {
    let px = |n: i64| Fx::from_num(n * 3) / Fx::from_num(160);
    assert_eq!(economy::extract_radius(RES_WOOD), px(40));
    assert_eq!(economy::extract_radius(RES_STONE), px(50));
    assert_eq!(economy::extract_radius(economy::RES_FOOD), px(80));
    assert_eq!(economy::drop_radius_sq(), Fx::ONE / 2);
}

/// Объекты ресурсов и приказ добычи — часть снапшота и state-hash;
/// load(save(w)) шагает бит-в-бит так же.
#[test]
fn nodes_in_snapshot_and_determinism() {
    let mut a = world();
    let b = world();
    assert_eq!(state_hash(&a), state_hash(&b));
    a.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let node = a.spawn_resource_node(RES_WOOD, Map::tile_center(14, 10), 500);
    let p = a.spawn(0, CLASS_PEASANT, Map::tile_center(13, 10));
    a.step(&[Command::Gather {
        units: vec![p],
        node,
    }]);
    assert_ne!(state_hash(&a), state_hash(&b));

    let mut restored = load(&save(&a).unwrap()).unwrap();
    assert_eq!(state_hash(&restored), state_hash(&a));
    let mut original = a.clone();
    for _ in 0..400 {
        original.step(&[]);
        restored.step(&[]);
    }
    assert_eq!(
        state_hash(&original),
        state_hash(&restored),
        "восстановленный мир обязан шагать так же"
    );
    assert!(original.resources(0)[RES_WOOD as usize] > 0, "ходка прошла");
}

/// Точка сдачи лежит на футпринте склада, а сам склад непроходим — значит
/// крестьянин обязан останавливаться рядом, а не «внутри» здания.
#[test]
fn peasant_delivers_from_outside_the_footprint() {
    let mut w = world();
    let store = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let node = w.spawn_resource_node(RES_WOOD, Map::tile_center(16, 10), 1000);
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(15, 10));
    w.step(&[Command::Gather {
        units: vec![p],
        node,
    }]);
    for _ in 0..1200 {
        w.step(&[]);
        if w.resources(0)[RES_WOOD as usize] > 0 {
            break;
        }
    }
    assert!(w.resources(0)[RES_WOOD as usize] > 0);
    let u = w.unit(p).unwrap();
    let (tx, ty) = Map::tile_of(u.pos);
    assert!(!w.map.is_blocked(tx, ty), "крестьянин не внутри склада");
    // и он всё же дотянулся до одной из ячеек склада
    let b = w.building(store).unwrap();
    let f = &w.building_classes[b.class as usize].footprint;
    assert!(f
        .cells_at(b.anchor)
        .any(|(hx, hz)| (half_cell_center(hx, hz) - u.pos).len_sq() < Fx::from_num(4)));
}

/// Приказ Gather снимает боевую цель и standground, а добывающий крестьянин
/// сам целей не ищет (в бою его надо переключать явным приказом).
#[test]
fn gathering_peasant_does_not_seek_targets() {
    let mut w = world();
    w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let node = w.spawn_resource_node(RES_WOOD, Map::tile_center(20, 20), 1000);
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(20, 20));
    // Враг вплотную — и ему запрещено атаковать: тест про СОБСТВЕННУЮ
    // инициативу добытчика. Если врагу дать ударить, крестьянин ответит —
    // это уже контратака «сабля против выстрела» (miscext2.script:484), она
    // проверяется в `tests/orders.rs`.
    let foe = w.spawn(
        1,
        CLASS_PEASANT,
        V2::new(Fx::from_num(41) / 2, Fx::from_num(41) / 2),
    );
    w.step(&[
        Command::SearchEnemy {
            units: vec![foe],
            on: false,
        },
        Command::Gather {
            units: vec![p],
            node,
        },
    ]);
    for _ in 0..40 {
        w.step(&[]);
    }
    assert!(
        w.unit(p).unwrap().chase.is_none(),
        "добытчик не должен гнаться за целями"
    );
}

/// Замер записи реестра `sim.resource-grid`: `can_place_building` на 10000
/// объектов ресурсов через решётку окружения обязан упасть на порядки против
/// полного перебора (судейский замер `coverage/behavior.ron`: 1.02 мс).
///
/// Тест `#[ignore]` — это бенч, а не проверка: числа печатаются, гейт его не
/// гоняет. Запуск: `cargo test -p sim --test economy -- --ignored --nocapture
/// place_building`.
#[test]
#[ignore]
fn place_building_scales_with_the_grid() {
    use std::time::Instant;
    // Большая карта и 10000 деревьев равномерным ковром.
    let side = 400i32; // 160000 тайлов — с запасом под 10000 нод
    let mut w = World::new(
        1,
        Map::open(side as u32, side as u32),
        sim::scenario::m1_classes(),
    )
    .with_building_classes(vec![store_class()]);
    let n = 10_000;
    // Шаг ковра целочисленно: (side-4) / isqrt(n). Float в ядре запрещён,
    // включая тесты (гейт `ci.ps1`), поэтому isqrt на u64.
    let step = ((side as i64 - 4) / (n as u64).isqrt() as i64).max(1) as i32;
    // КАМЕНЬ, а не дерево: дерево постановке не мешает вовсе
    // (`res_min_dist`: `RES_WOOD => None`, misc.script:4658-4661), и грид, и
    // перебор одинаково вернули бы «можно» — замер стал бы бессмысленным.
    let mut placed = 0;
    let mut y = 2;
    'outer: while y < side - 2 {
        let mut x = 2;
        while x < side - 2 {
            w.spawn_resource_node(RES_STONE, Map::tile_center(x, y), STONE_HITS);
            placed += 1;
            if placed >= n {
                break 'outer;
            }
            x += step;
        }
        y += step;
    }
    w.rebuild_node_grid();
    assert_eq!(w.nodes_alive(), n);

    // Точки постановки: сетка по всей карте, чтобы попадать и в пустоту, и в лес.
    let probes: Vec<V2> = (0..2000)
        .map(|k| {
            let px = 4 + (k * 7 % (side - 8));
            let py = 4 + (k * 13 % (side - 8));
            Map::tile_center(px, py)
        })
        .collect();

    // Время в НАНОСЕКУНДАХ на вызов (целое): float в ядре запрещён.
    let calls = 5 * probes.len() as u128;

    // Через решётку (как в продукте).
    let t = Instant::now();
    let mut ok = 0usize;
    for _ in 0..5 {
        for p in &probes {
            if w.can_place_building(0, 0, *p).is_ok() {
                ok += 1;
            }
        }
    }
    let per_grid_ns = t.elapsed().as_nanos() / calls;

    // Полный перебор — эталон «как было до записи реестра»: та же по-осевая
    // проверка камня (env 0.5 + 0.45 = 0.95 тайла), но по ВСЕМ живым нодам,
    // без решётки. Должен дать ТО ЖЕ число принятых мест, что и грид.
    let footprint = w.building_classes[0].footprint.clone();
    let need = Fx::ONE / 2 + Fx::from_num(45) / 100; // env + 0.45 для камня
    let t = Instant::now();
    let mut ok2 = 0usize;
    for _ in 0..5 {
        for p in &probes {
            let anchor = sim::building::half_cell_of(*p);
            let mut hit = false;
            for (hx, hz) in footprint.cells_at(anchor) {
                let c = half_cell_center(hx, hz);
                for node in w.nodes.iter().filter(|n| n.alive) {
                    let d = node.pos - c;
                    if d.x.abs() < need && d.y.abs() < need {
                        hit = true;
                        break;
                    }
                }
                if hit {
                    break;
                }
            }
            if !hit {
                ok2 += 1;
            }
        }
    }
    let per_scan_ns = t.elapsed().as_nanos() / calls;
    assert_eq!(
        ok, ok2,
        "решётка и перебор обязаны принимать одни и те же места"
    );

    eprintln!(
        "can_place_building @ {n} нод: решётка {per_grid_ns} нс, полный перебор {per_scan_ns} нс, \
         ускорение ×{} (принято {ok}/{ok2})",
        per_scan_ns / per_grid_ns.max(1)
    );
    assert!(
        per_grid_ns * 20 < per_scan_ns,
        "решётка обязана быть на порядок быстрее: {per_grid_ns} нс против {per_scan_ns} нс"
    );
}

/// Сценарий `gathering` (голден-корпус) действительно работает: склад стоит,
/// роща частично выедена, дерево у игрока накопилось.
#[test]
fn gathering_scenario_produces_wood() {
    let r = sim::scenario::gathering(12, 1500, 15);
    let w = r.run_with(|_, _| {});
    assert_eq!(w.buildings_alive(), 1, "склад обязан встать");
    assert!(
        w.resources(0)[RES_WOOD as usize] > PORTION[RES_WOOD as usize],
        "добыто дерева: {}",
        w.resources(0)[RES_WOOD as usize]
    );
    // Деревья больше не исчезают: выеденное становится пнём и остаётся
    // ресурсом (спека §3.7), поэтому считаем пни, а не убыль.
    let stumps = w.nodes.iter().filter(|n| n.alive && n.stump).count();
    assert!(
        stumps > 0,
        "часть рощи обязана быть срублена в пни: живых {} из {}",
        w.nodes_alive(),
        r.nodes.len()
    );
}

/// НОША ЖИВЁТ НА ЮНИТЕ, а не в приказе (`TObj.restype`/`TObj.resamount`,
/// unit.script:2687-2688): приказ «идти сюда» посреди рубки не выбивает бревно
/// из рук, и по этой ноше клиент рисует `walkwood`/`idlewood`
/// (`settagstates.inc:123-131`).
#[test]
fn carry_survives_an_interrupting_move_order() {
    let mut w = world();
    w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let node = w.spawn_resource_node(RES_WOOD, Map::tile_center(20, 20), 1000);
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(20, 20));
    w.step(&[Command::Gather {
        units: vec![p],
        node,
    }]);
    // Три удара по 11 тиков — ноша неполная, до склада дело не дошло.
    for _ in 0..25 {
        w.step(&[]);
    }
    let hit = w.unit(p).unwrap().carry;
    assert_eq!(hit.kind, Some(RES_WOOD), "в руках дерево");
    assert!(
        hit.amount > 0 && !hit.full(),
        "ноша набирается, но не полна"
    );

    w.step(&[Command::Move {
        units: vec![p],
        goal: Map::tile_center(30, 30),
        attack: false,
        dir: V2::ZERO,
    }]);
    assert!(
        !matches!(w.unit(p).unwrap().order, Order::Gather { .. }),
        "приказ добычи снят"
    );
    let after = w.unit(p).unwrap().carry;
    assert_eq!(after, hit, "ноша осталась в руках вместе с видом ресурса");
    assert_eq!(
        after.shown(),
        Some(RES_WOOD),
        "тег ресурса виден: resamount>0"
    );
}

/// `_unit_OrderGainResource` обнуляет ношу ТОЛЬКО при смене вида
/// (`if TRes.itype <> obj.restype then restype := …; resamount := 0`,
/// unit.script:5541-5545): по тому же виду крестьянин ДОСЧИТЫВАЕТ ходку.
#[test]
fn new_gather_order_keeps_the_load_of_the_same_kind() {
    let mut w = world();
    w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let tree = w.spawn_resource_node(RES_WOOD, Map::tile_center(20, 20), 1000);
    let other = w.spawn_resource_node(RES_WOOD, Map::tile_center(21, 20), 1000);
    let rock = w.spawn_resource_node(RES_STONE, Map::tile_center(22, 20), STONE_HITS);
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(20, 20));
    w.step(&[Command::Gather {
        units: vec![p],
        node: tree,
    }]);
    for _ in 0..25 {
        w.step(&[]);
    }
    let load = w.unit(p).unwrap().carry.amount;
    assert!(load > 0);

    // Тот же вид — ноша цела.
    w.step(&[Command::Gather {
        units: vec![p],
        node: other,
    }]);
    assert_eq!(
        w.unit(p).unwrap().carry,
        sim::Carry {
            kind: Some(RES_WOOD),
            amount: load
        },
        "по тому же виду ресурса ноша не сбрасывается"
    );

    // Другой вид — ноша потеряна вместе с видом.
    w.step(&[Command::Gather {
        units: vec![p],
        node: rock,
    }]);
    assert_eq!(
        w.unit(p).unwrap().carry,
        sim::Carry {
            kind: Some(RES_STONE),
            amount: 0
        },
        "смена вида ресурса роняет бревно"
    );
}

/// Полная ноша упирается в потолок `_res_GetHitsNeeded` и не растёт дальше
/// (`resamount := hitsneeded`, unit.script:9658-9661), а сдача обнуляет и вид,
/// и количество (`:9712-9713`).
#[test]
fn carry_caps_at_hits_needed_and_empties_on_delivery() {
    let mut w = world();
    w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let node = w.spawn_resource_node(RES_WOOD, Map::tile_center(14, 10), 1000);
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(13, 10));
    w.step(&[Command::Gather {
        units: vec![p],
        node,
    }]);
    let mut peak = 0u16;
    let mut emptied = false;
    for _ in 0..1200 {
        w.step(&[]);
        let c = w.unit(p).unwrap().carry;
        peak = peak.max(c.amount);
        if w.resources(0)[RES_WOOD as usize] > 0 {
            emptied = c == sim::Carry::NONE;
            break;
        }
    }
    assert_eq!(
        peak, HITS_NEEDED[RES_WOOD as usize],
        "потолок ноши — gc_resource_hitsneeded_wood = 14"
    );
    assert!(
        emptied,
        "на складе руки пустеют: restype := none, resamount := 0"
    );
}

// ---- Точка сдачи: `ResourcePoint` из objcustom.cfg -----------------------

/// Маска `.prop` как футпринт: ячейка маски = ПОЛТАЙЛА.
fn mask(rows: &[&str]) -> Footprint {
    Footprint::from_mask(&rows.iter().map(|s| (*s).to_string()).collect::<Vec<_>>())
}

/// Сотые мировой единицы `objcustom.cfg` -> точка сдачи.
fn door(x: i64, z: i64) -> V2 {
    V2::new(Fx::from_num(x) / 100, Fx::from_num(z) / 100)
}

/// Склад `eursto`: маска — eursto.prop:47-51, точка сдачи `(0.20, -1.69)` —
/// objcustom.cfg (запись `sid = eursto`, секция `ResourcePoint`).
fn eursto() -> BuildingClass {
    let mut c = BuildingClass::simple(
        "eursto",
        10_000,
        mask(&["0000000", "0000010", "1100010", "0000010", "0000000"]),
    );
    c.resource_base[RES_WOOD as usize] = true;
    c.clearance = 0;
    c.resource_point = Some(door(20, -169));
    c
}

/// Мельница `eurmil`: маска — eurmil.prop:47-51, точка сдачи `(-0.02, -1.61)`
/// — objcustom.cfg (запись `sid = eurmil`).
fn eurmil() -> BuildingClass {
    let mut c = BuildingClass::simple(
        "eurmil",
        10_000,
        mask(&["00100", "01110", "11111", "01110", "00100"]),
    );
    c.resource_base[RES_FOOD as usize] = true;
    c.clearance = 0;
    c.resource_point = Some(door(-2, -161));
    c
}

/// Довести крестьянина до первой сдачи и вернуть `(здание, позиция на тике
/// зачисления, позиция на предыдущем тике)`.
fn run_to_delivery(class: BuildingClass, kind: u8) -> (V2, V2, V2, V2) {
    let mut w = World::new(11, Map::open(48, 48), sim::scenario::m1_classes())
        .with_building_classes(vec![class]);
    let b = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let centre = w.building(b).unwrap().pos();
    let off = w.building_classes[w.building(b).unwrap().class as usize]
        .resource_point
        .expect("точка сдачи задана");
    // Ресурс к востоку: крестьянин подходит к складу СБОКУ, а не со стороны
    // крыльца — именно на этом до правки терялись полтора метра.
    let node = w.spawn_resource_node(kind, Map::tile_center(16, 10), 100_000);
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(15, 10));
    w.step(&[Command::Gather {
        units: vec![p],
        node,
    }]);
    for _ in 0..4000 {
        let before = w.unit(p).unwrap().pos;
        w.step(&[]);
        if w.resources(0)[kind as usize] > 0 {
            return (centre, centre + off, w.unit(p).unwrap().pos, before);
        }
    }
    panic!("крестьянин так и не сдал ношу");
}

/// Сдача засчитывается по расстоянию до ТОЧКИ СДАЧИ склада
/// (`objprop.resourcePoint` + `dstSqr < 0.5`, unit.script:9702-9705), а не до
/// центра и не до контура.
///
/// Число — квадрат радиуса `gc_gameplay_resourceDropRadiusSqr = 0.5`
/// (ЛОКАЛЬНАЯ константа, unit.script:9704; одноимённая глобальная
/// `= 3*3`, dmscript.global:210/220, к сдаче отношения не имеет).
/// Проверяется с обеих сторон: на тике зачисления крестьянин ВНУТРИ круга,
/// на предыдущем — снаружи, то есть раньше времени не сдал.
#[test]
fn storehouse_delivery_fires_only_at_the_resource_point() {
    let (centre, door, at, prev) = run_to_delivery(eursto(), RES_WOOD);
    let limit = Fx::ONE / 2;
    assert!(
        (at - door).len_sq() < limit,
        "сдача обязана случиться внутри круга 0.5 от точки сдачи, было {}",
        (at - door).len_sq()
    );
    assert!(
        (prev - door).len_sq() >= limit,
        "на предыдущем тике крестьянин был ещё снаружи круга, было {}",
        (prev - door).len_sq()
    );
    // Сторож регрессии: до импорта `ResourcePoint` точкой сдачи был центр
    // соседнего тайла, и ноша засчитывалась за 2.48 тайла от центра склада —
    // мешок «не доносился» (баг владельца №5).
    assert!(
        (at - centre).len_sq() < Fx::from_num(4),
        "сдача дальше двух тайлов от центра склада — мешок не донесён, было {}",
        (at - centre).len_sq()
    );
}

/// То же для мельницы: правило одно на все приёмники — ветка
/// `gc_obj_usage_storage, gc_obj_usage_mill, gc_obj_usage_center`
/// (unit.script:9622) и один и тот же порог (unit.script:9704).
#[test]
fn mill_delivery_fires_only_at_the_resource_point() {
    let (centre, door, at, prev) = run_to_delivery(eurmil(), RES_FOOD);
    let limit = Fx::ONE / 2;
    assert!(
        (at - door).len_sq() < limit,
        "сдача еды обязана случиться внутри круга 0.5 от точки сдачи, было {}",
        (at - door).len_sq()
    );
    assert!(
        (prev - door).len_sq() >= limit,
        "на предыдущем тике крестьянин был ещё снаружи круга, было {}",
        (prev - door).len_sq()
    );
    assert!(
        (at - centre).len_sq() < Fx::from_num(4),
        "сдача дальше двух тайлов от центра мельницы, было {}",
        (at - centre).len_sq()
    );
}

/// Общая завязка кирпича N-K135: единственный склад ДАЛЕКО, роща у края,
/// крестьянин набирает полную ношу и уходит в ходку. Возвращает мир, юнита и
/// хэндл склада ходки на тике смены фазы.
fn trip_to_a_far_store() -> (World, sim::UnitId, sim::building::BuildingId) {
    let mut w = world();
    let far = w.place_building(0, 0, Map::tile_center(8, 20)).unwrap();
    let node = w.spawn_resource_node(RES_WOOD, Map::tile_center(34, 20), 1000);
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(33, 20));
    w.step(&[Command::Gather {
        units: vec![p],
        node,
    }]);
    let mut store = None;
    for _ in 0..600 {
        w.step(&[]);
        if let Order::Gather {
            phase: GatherPhase::ToStore { store: s },
            ..
        } = w.unit(p).unwrap().order
        {
            store = s;
            break;
        }
    }
    assert_eq!(store, Some(far), "ходка началась к единственному складу");
    // Даём отойти от дерева, чтобы новый склад оказался ближе старого.
    for _ in 0..60 {
        w.step(&[]);
    }
    (w, p, far)
}

/// Склад ходки в приказе крестьянина (или `None`, если он уже сдал).
fn trip_store(w: &World, p: sim::UnitId) -> Option<sim::building::BuildingId> {
    match w.unit(p).unwrap().order {
        Order::Gather {
            phase: GatherPhase::ToStore { store },
            ..
        } => store,
        _ => None,
    }
}

/// N-K135: ЖИВОЙ склад ходки крестьянин по дороге не меняет, даже если рядом
/// построили другой. `_unit_DoReturnToStorehouse` начинает с `bDoSearch :=
/// True` (unit.script:9611), но живое здание-склад в `STO` гасит флаг
/// (`:9620-9622`) и лишь переставляет точку сдачи ТОГО ЖЕ склада (`:9626`);
/// до пере-поиска (`:9633`, `_unit_GetNearestStorehouse` на `:9635`) дело не
/// доходит.
#[test]
fn living_store_of_the_trip_is_never_re_searched() {
    let (mut w, p, far) = trip_to_a_far_store();
    let pos = w.unit(p).unwrap().pos;
    // Склад ВПЛОТНУЮ к крестьянину — заведомо ближе прежнего.
    let near = w
        .place_building(0, 0, V2::new(pos.x, pos.y + Fx::from_num(5)))
        .unwrap();
    let d = |w: &World, b: sim::building::BuildingId| {
        (w.buildings[b.index as usize].pos() - pos).len_sq()
    };
    assert!(
        d(&w, near) < d(&w, far),
        "новый склад обязан быть ближе, иначе тест ничего не ловит"
    );
    for _ in 0..3000 {
        w.step(&[]);
        if w.resources(0)[RES_WOOD as usize] > 0 {
            break;
        }
        if let Some(s) = trip_store(&w, p) {
            assert_eq!(s, far, "склад ходки сменился по дороге");
        }
    }
    assert_eq!(
        w.resources(0)[RES_WOOD as usize],
        PORTION[RES_WOOD as usize],
        "ноша обязана доехать до ДАЛЬНЕГО склада"
    );
    let at = w.unit(p).unwrap().pos;
    assert!(
        (at - w.buildings[far.index as usize].pos()).len_sq() < Fx::from_num(4),
        "сдача случилась не у дальнего склада, а в {at:?}"
    );
}

/// Обратная сторона того же условия: МЁРТВЫЙ склад залипание снимает.
/// `if (not TObj(pobj).bdead)` (unit.script:9620) ложно, `bDoSearch` остаётся
/// истинным, и на `:9635` ищется новый склад.
#[test]
fn dead_store_of_the_trip_is_replaced() {
    let (mut w, p, far) = trip_to_a_far_store();
    let pos = w.unit(p).unwrap().pos;
    let near = w
        .place_building(0, 0, V2::new(pos.x, pos.y + Fx::from_num(5)))
        .unwrap();
    w.demolish_building(far);
    w.step(&[]);
    assert_eq!(
        trip_store(&w, p),
        Some(near),
        "мёртвый склад обязан отпустить ходку на ближайший живой"
    );
    for _ in 0..600 {
        w.step(&[]);
        if w.resources(0)[RES_WOOD as usize] > 0 {
            break;
        }
    }
    assert_eq!(
        w.resources(0)[RES_WOOD as usize],
        PORTION[RES_WOOD as usize],
        "ноша обязана уехать в новый склад"
    );
}

/// Владелец склада — условие СДАЧИ, а не залипания: ветка приёма ноши целиком
/// под `GetGameObjectPlayerHandleByHandle(storehouseHnd) = ...(goHnd)`
/// (unit.script:9690), а `bDoSearch` погас раньше, на живом `STO` (`:9622`).
/// Значит захваченный по дороге склад ношу не примет, но и другого крестьянин
/// не ищет — доходит и стоит с полной ношей.
#[test]
fn captured_store_neither_takes_the_load_nor_frees_the_trip() {
    let (mut w, p, far) = trip_to_a_far_store();
    let pos = w.unit(p).unwrap().pos;
    w.place_building(0, 0, V2::new(pos.x, pos.y + Fx::from_num(5)))
        .unwrap();
    w.buildings[far.index as usize].owner = 1;
    for _ in 0..3000 {
        w.step(&[]);
        assert_eq!(
            trip_store(&w, p),
            Some(far),
            "чужой склад ходку не отпускает: STO жив, bDoSearch погас"
        );
    }
    assert_eq!(
        w.resources(0)[RES_WOOD as usize],
        0,
        "в чужой склад ношу сдавать нельзя"
    );
    assert_eq!(
        w.unit(p).unwrap().carry.amount,
        HITS_NEEDED[RES_WOOD as usize],
        "ноша осталась полной"
    );
}
