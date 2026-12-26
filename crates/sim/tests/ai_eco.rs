//! Эконом-бутстрап бота: сцена «бот против пустоты» (`sim.ai-skirmish` §5.2,
//! §5.3, §5.5 строка 1, §5.6; кирпич N-K15).
//!
//! Числа — из `docs/spec/ai-skirmish.md`, ссылки `файл:строка` — на
//! Steam-копию оригинала (`EAI` =
//! `data/scripts/units/global.inc/progresseconomicai.inc`).

use sim::ai::{bot_flag, AI_PERIOD};
use sim::economy::{RES_FOOD, RES_WOOD};
use sim::nation::ai_role;
use sim::snapshot::state_hash;
use sim::{BuildingClass, Footprint, Fx, Map, Order, ProduceEntry, UnitClass, World, V2};

/// Австрия — нация по умолчанию слота (cid 0).
const CID: u8 = 0;

/// sid члена нации Австрии с данной ролью (`aiunit[cid][airole]`,
/// `AIL:428-466`).
fn sid_of(role: u8) -> String {
    sim::nation::build(CID)
        .members
        .iter()
        .skip(1)
        .find(|m| m.airole == role)
        .unwrap_or_else(|| panic!("у Австрии нет члена с ролью {role}"))
        .sid
        .clone()
}

/// Крестьянин нации с `usage = gc_obj_usage_peasant` (dmscript.global:330).
fn classes() -> Vec<UnitClass> {
    let mut c = sim::scenario::m1_classes()[0].clone();
    c.sid = sid_of(ai_role::PEASANT);
    c.usage = sim::class::USAGE_PEASANT;
    c.weapon = None;
    c.price = [50, 0, 0, 0, 0, 0];
    vec![c]
}

/// Здание роли `role`: маленькая маска, дешёвая цена, быстрая стройка.
/// Классы обязаны идти по возрастанию sid — по нему они ищутся двоичным
/// поиском (`classgen::building_index_for`).
fn building(role: u8, price_wood: i64) -> BuildingClass {
    let mut c = BuildingClass::simple(&sid_of(role), 1000, Footprint::rect(2, 2));
    c.price = [0, price_wood, 0, 0, 0, 0];
    c.buildtime = 100;
    c.build_ticks = 40;
    c.usage = match role {
        ai_role::MILL => 1,   // gc_obj_usage_mill
        ai_role::CENTER => 3, // gc_obj_usage_center
        _ => 0,
    };
    c
}

fn buildings() -> Vec<BuildingClass> {
    let mut v = vec![building(ai_role::MILL, 100), building(ai_role::CENTER, 150)];
    // Ратуша нанимает крестьян (`buildlink[cid][peasant]`, `AIL:395-426`).
    for b in v.iter_mut() {
        if b.usage == 3 {
            b.produces = vec![ProduceEntry::new(0, 0, 0)];
        }
    }
    v.sort_by(|a, b| a.sid.cmp(&b.sid));
    v
}

/// Сцена: бот-одиночка, 18 крестьян сеткой у точки старта (набор по умолчанию,
/// `docs/spec/start-layout.md` §1), лес поодаль, 1000 каждого ресурса
/// («Нормальные», `initmapgen.inc:158-162`).
fn bot_world() -> World {
    bot_world_seeded(9)
}

/// [`bot_world`] с заданным сидом — «характер» бота читается из
/// [`World::rng`], поэтому от сида зависит.
fn bot_world_seeded(seed: u64) -> World {
    let mut w = World::new(seed, Map::open(64, 64), classes());
    w.building_classes = buildings();
    w.start_match(&[0, 1]);
    w.set_bot(0, true);
    w.set_resources(0, [1000; sim::NUM_RESOURCES]);
    for i in 0..18i32 {
        let p = V2::from_int(20 + i % 6, 20 + i / 6);
        w.spawn(0, 0, p);
    }
    // Противник существует, но пассивен: без него матч кончается по
    // `_misc_CheckEndGame` и ИИ перестаёт получать заходы (`progress.inc:177`).
    w.spawn(1, 0, V2::from_int(60, 60));
    // Лес: 12 деревьев в двух ячейках res-grid у (32, 20) и (36, 20).
    for c in [32, 36] {
        for i in 0..6 {
            w.spawn_resource_node(RES_WOOD, V2::from_int(c + i % 3, 20 + i / 3), 50);
        }
    }
    w
}

fn peasant_count(w: &World, owner: u8) -> usize {
    w.units
        .iter()
        .filter(|u| u.alive && u.owner == owner)
        .count()
}

/// §5.2: ПЕРВЫЙ заход — только инициализация (`EAI:3910-3919`). Центр —
/// центроид крестьян (`_ai_FindCenter`, `EAI:1573-1603`), действий нет.
#[test]
fn first_pass_only_initializes() {
    let mut w = bot_world();
    w.step(&[]); // тик 0: 0 % 48 == 0 — заход слота 0
    let ai = w.player(0).ai();
    assert!(ai.center_found, "центр найден на первом заходе");
    // Сетка 6x3 от (20,20): центроид = (22.5, 21).
    assert_eq!(ai.center.x, Fx::from_num(45) / 2);
    assert_eq!(ai.center.y, Fx::from_num(21));
    assert!(ai.projects.is_empty(), "на первом заходе действий нет");
    assert_eq!(w.buildings.len(), 0, "ни одного котлована");
}

/// §5.2: центр фиксируется НАВСЕГДА (`EAI:3913-3914`) — даже если крестьяне
/// разошлись, он не пересчитывается.
#[test]
fn center_is_frozen() {
    let mut w = bot_world();
    w.step(&[]);
    let center = w.player(0).ai().center;
    for u in w.units.iter_mut() {
        u.pos = V2::from_int(60, 60);
    }
    for _ in 0..AI_PERIOD * 3 {
        w.step(&[]);
    }
    assert_eq!(w.player(0).ai().center, center, "центр не пересчитывается");
}

/// §5.3 + §5.5 строка 1: во втором заходе бот закладывает ДВА котлована —
/// ратушу и мельницу (`EAI:2688-2694`), и по LIFO (`EAI:3273`) первой в работу
/// уходит ратуша (её идея добавлена ВТОРОЙ).
#[test]
fn lays_town_hall_and_mill() {
    let mut w = bot_world();
    for _ in 0..=AI_PERIOD {
        w.step(&[]);
    }
    let projects = &w.player(0).ai().projects;
    assert_eq!(projects.len(), 2, "две стройплощадки: ратуша и мельница");
    assert_eq!(projects[0].role, ai_role::CENTER, "LIFO: ратуша первой");
    assert_eq!(projects[1].role, ai_role::MILL);
    assert!(projects.iter().all(|p| p.site.is_some()), "места найдены");
    assert_eq!(w.buildings.len(), 2, "два котлована");
    // Крестьяне позваны на стройку (`_ai_CallPeasantsToBuildProject`).
    let called: u32 = projects.iter().map(|p| u32::from(p.called)).sum();
    let builders = w
        .units
        .iter()
        .filter(|u| matches!(u.order, Order::Build { .. }))
        .count() as u32;
    assert!(builders > 0, "на стройку позваны крестьяне");
    // Позванный на стройку выходит из `freepeasant` (`EAI:3495`), поэтому
    // раскладка на дерево его в этом же заходе не перехватывает.
    assert_eq!(builders, called, "все позванные и остались строителями");
}

/// §5.3: ровно 2 свободных крестьянина за заход уходят на ДЕРЕВО
/// (`EAI:988-989` — единственная живая ветка при нулевом `resbalance`).
#[test]
fn exactly_two_peasants_go_to_wood_per_pass() {
    let mut w = bot_world();
    // Денег нет — стройка и найм отпадают, остаётся только раскладка.
    w.set_resources(0, [0; sim::NUM_RESOURCES]);
    for _ in 0..=AI_PERIOD {
        w.step(&[]);
    }
    let on_wood = |w: &World| {
        w.units
            .iter()
            .filter(|u| matches!(u.order, Order::Gather { kind: RES_WOOD, .. }))
            .count()
    };
    assert_eq!(on_wood(&w), 2, "первый рабочий заход: ровно двое на дерево");
    for _ in 0..AI_PERIOD {
        w.step(&[]);
    }
    assert_eq!(on_wood(&w), 4, "следующий заход: ещё двое");
}

/// §5.3 «стартовый разгон крестьян» (`EAI:3172-3184`): при еде ≥ 700 заказ =
/// `ратуш*2`; пока ратуш нет, `_ai_TryUnit` с `count = 0` не делает ничего
/// (`EAI:1369`).
#[test]
fn peasant_boost_needs_a_town_hall() {
    let mut w = bot_world();
    let mut res = [1000i64; sim::NUM_RESOURCES];
    res[RES_FOOD as usize] = 1000; // >= 700 → нужен `ратуш*2`
    w.set_resources(0, res);
    for _ in 0..=AI_PERIOD {
        w.step(&[]);
    }
    let queued: i32 = w
        .buildings
        .iter()
        .flat_map(|b| b.orders.iter())
        .map(|o| o.amount.max(0))
        .sum();
    assert_eq!(queued, 0, "без достроенной ратуши крестьян не заказать");

    // Достраиваем ратушу руками и ждём следующего захода.
    let center_class = w
        .building_classes
        .iter()
        .position(|c| c.usage == 3)
        .unwrap() as u16;
    w.place_building_forced(0, center_class, V2::from_int(40, 40));
    let before = peasant_count(&w, 0);
    for _ in 0..AI_PERIOD {
        w.step(&[]);
    }
    let queued: i32 = w
        .buildings
        .iter()
        .flat_map(|b| b.orders.iter())
        .map(|o| o.amount.max(0))
        .sum();
    assert!(
        queued > 0 || peasant_count(&w, 0) > before,
        "ратуша есть — крестьяне заказаны"
    );
}

/// `_ai_ProduceUnits` (`EAI:3242-3266`), сцена вердикта: ДВЕ ратуши, в одной
/// уже висит конечный заказ. Оригинал выбрасывает занятое здание из списка
/// (`EAI:3252-3254`) ДО подсчёта `inProduce` (`EAI:3258`), поэтому чужая
/// очередь заказ не урезает: при `needpeasants = ратуш*2 = 4` в свободную
/// ратушу уходят все 4, а не 3.
#[test]
fn busy_building_does_not_shrink_the_order() {
    let mut w = bot_world();
    w.step(&[]); // инициализация
    let center_class = w
        .building_classes
        .iter()
        .position(|c| c.usage == 3)
        .unwrap() as u16;
    let busy = w
        .place_building_forced(0, center_class, V2::from_int(40, 40))
        .unwrap();
    w.place_building_forced(0, center_class, V2::from_int(48, 40))
        .unwrap();
    // Еда >= 700 → needpeasants = ратуш*2 = 4 (`EAI:3175-3179`).
    w.set_resources(0, [5000; sim::NUM_RESOURCES]);
    // В одной ратуше — конечный заказ на 1 (это и есть «здание занято»).
    w.step(&[sim::Command::Produce {
        buildings: vec![busy],
        class: 0,
        amount: 1,
    }]);
    for _ in 1..AI_PERIOD {
        w.step(&[]);
    }
    let ordered = |w: &World, b: sim::BuildingId| -> i32 {
        w.building(b)
            .map(|bl| bl.orders.iter().map(|o| o.amount.max(0)).sum())
            .unwrap_or(0)
    };
    let free = sim::BuildingId {
        index: 1,
        generation: w.buildings[1].generation,
    };
    assert_eq!(ordered(&w, free), 4, "в свободную ратушу ушёл ПОЛНЫЙ заказ");
    assert!(
        ordered(&w, busy) <= 1,
        "занятая ратуша нового заказа не получила"
    );
}

/// §5.3: эра переключается в `era_wood` по факту ДОСТРОЕННОЙ мельницы
/// (`EAI:2685-2686`; `unitsamount` считает здания только при `bbuilt`,
/// `EAI:1702`), и слот стройплощадки при этом освобождается
/// (`_ai_ControlConstruction`, `EAI:3521-3523`).
#[test]
fn era_switches_when_mill_is_built() {
    let mut w = bot_world();
    for _ in 0..=AI_PERIOD {
        w.step(&[]);
    }
    assert_eq!(w.player(0).ai().era, 0, "пока мельницы нет — эра еды");
    // Достраиваем мельницу руками: стройка крестьянами — отдельная механика.
    let mill_class = w
        .building_classes
        .iter()
        .position(|c| c.usage == 1)
        .unwrap() as u16;
    w.place_building_forced(0, mill_class, V2::from_int(45, 45));
    for _ in 0..AI_PERIOD {
        w.step(&[]);
    }
    assert_eq!(w.player(0).ai().era, 1, "мельница достроена — эра дерева");
}

/// Детерминизм (правило ядра): два одинаковых мира после 400 тиков дают один
/// state-hash, и бот за это время успел и построить, и добыть.
#[test]
fn bootstrap_is_deterministic() {
    let mut a = bot_world();
    let mut b = bot_world();
    for _ in 0..400 {
        a.step(&[]);
        b.step(&[]);
    }
    assert_eq!(
        state_hash(&a),
        state_hash(&b),
        "два прогона эконом-бутстрапа разошлись"
    );
    assert!(!a.buildings.is_empty(), "бот заложил здания");
    assert!(
        a.units
            .iter()
            .any(|u| matches!(u.order, Order::Gather { kind: RES_WOOD, .. })),
        "бот послал крестьян на дерево"
    );
}

/// Снапшот-инвариант: состояние бота (центр, эра, стройплощадки) переживает
/// сохранение и загрузку — иначе реджойн разошёлся бы.
#[test]
fn ai_state_survives_snapshot() {
    let mut w = bot_world();
    for _ in 0..200 {
        w.step(&[]);
    }
    let bytes = sim::snapshot::save(&w).expect("снапшот");
    let mut back = sim::snapshot::load(&bytes).expect("загрузка");
    assert_eq!(w.player(0).ai(), back.player(0).ai());
    for _ in 0..100 {
        w.step(&[]);
        back.step(&[]);
    }
    assert_eq!(
        state_hash(&w),
        state_hash(&back),
        "после загрузки разошлось"
    );
}
// ---- «характер» бота (`_ai_SetupDevelopingStrategy`, `EAI:3783-3805`) -----

/// Все восемь флагов `bFlags` одним снимком — в порядке `gc_ai_flag_*`
/// (`G:489-498`).
fn character(w: &World) -> [bool; 8] {
    let ai = w.player(0).ai();
    [
        ai.flag(bot_flag::TRADE_COAL_ONCE),
        ai.flag(bot_flag::ECONOMIC_EXP),
        ai.flag(bot_flag::UNIQ_INF17),
        ai.flag(bot_flag::UNIQ_CAV17),
        ai.flag(bot_flag::DRAG_CAV17),
        ai.flag(bot_flag::UNIQ_INF18),
        ai.flag(bot_flag::HUSSAR),
        ai.flag(bot_flag::CUIRASSIERS),
    ]
}

/// ДАННЫЕ, а не формула: бот получает «характер» В ПРОДУКТЕ — на
/// инициализирующем заходе (`EAI:3917`), из [`World::rng`], и при
/// фиксированном сиде набор воспроизводим. Значение пиньнуто: любой сдвиг
/// потока ГПСЧ или порядка пяти бросков ломает этот тест.
#[test]
fn character_is_rolled_on_the_first_pass() {
    let mut w = bot_world();
    assert_eq!(w.player(0).ai().flags, 0, "до захода бросков не было");
    w.step(&[]); // тик 0: инициализирующий заход слота 0
                 // Сид 9, Австрия: уникальная пехота XVII/XVIII, кавалерия XVII и кирасиры.
                 // Значения перевыставлены в v86 (кирпич N-K64): фаза такта
                 // объекта тратит по броску на каждый спавн, и поток ГПСЧ к
                 // заходу ИИ приходит другим.
                 // Перевыставлены снова в v125 (кирпич N-K126): фаза
                 // самопоиска `lastsearchenemy := random` тратит ещё по
                 // броску на каждый спавн (`initial.inc:325`).
    let want = [
        false, // trade_coal_once — не «характер», ставится торговлей
        false, // economic_exp    — бросок 1
        true,  // uniq_inf17      — бросок 2
        true,  // uniq_cav17      — бросок 3
        false, // drag_cav17      — бросок 3
        true,  // uniq_inf18      — бросок 4
        false, // hussar          — бросок 5
        true,  // cuirassiers     — бросок 5
    ];
    assert_eq!(character(&w), want, "характер бота при сиде 9");
    assert!(
        w.player(0).ai().flags != 0,
        "сид 9 обязан дать непустой характер — иначе тест ничего не пиннит"
    );
}

/// Броски делаются РОВНО ОДИН РАЗ за партию (`EAI:3917` — ветка «ИИ ещё не
/// инициализирован»): следующие заходы характер не трогают.
#[test]
fn character_is_rolled_once() {
    let mut w = bot_world();
    w.step(&[]);
    let first = w.player(0).ai().flags;
    for _ in 0..(AI_PERIOD * 6) {
        w.step(&[]);
    }
    assert_eq!(w.player(0).ai().flags, first, "характер переброшен");
}

/// Характер зависит от сида (значит, идёт из [`World::rng`], а не из
/// умолчания) и одинаков у двух миров с одним сидом.
#[test]
fn character_follows_the_seed() {
    let mut a = bot_world();
    let mut b = bot_world();
    a.step(&[]);
    b.step(&[]);
    assert_eq!(character(&a), character(&b), "один сид — один характер");

    let mut seen = std::collections::BTreeSet::new();
    for seed in 0..24u64 {
        let mut w = bot_world_seeded(seed);
        w.step(&[]);
        seen.insert(w.player(0).ai().flags);
    }
    assert!(
        seen.len() >= 4,
        "24 сида дали лишь {} разных характеров — броски не случайны",
        seen.len()
    );
    assert!(
        seen.iter().any(|f| *f != 0),
        "ни у одного сида нет ни одного флага"
    );
}

/// Гренадёры — только у Шотландии (`cid_sco = 21`, `EAI:28`, `EAI:3800`):
/// у Австрии флаг не выпадает ни при одном сиде, у Шотландии выпадает.
#[test]
fn grenadier_flag_is_scottish_only() {
    let mut sco = 0;
    for seed in 0..64u64 {
        let mut w = bot_world_seeded(seed);
        w.step(&[]);
        assert!(
            !w.player(0).ai().flag(bot_flag::GRENADIER),
            "Австрия получила гренадёров при сиде {seed}"
        );

        let mut w = bot_world_seeded(seed);
        w.set_nation(0, 21);
        w.step(&[]);
        if w.player(0).ai().flag(bot_flag::GRENADIER) {
            sco += 1;
        }
    }
    assert!(
        sco > 0,
        "Шотландия не получила гренадёров ни разу за 64 сида"
    );
}

// ---- место под ратушу и склад (`_ai_FindBestPlaceForStorehouse`) ----------

/// Сцена под `EAI:440-541`: 18 крестьян сеткой у (20,20) — центроид
/// (22.5, 21), — ДОСТРОЕННАЯ ратуша (она же запись `storelist`, `EAI:1710`) в
/// заданной точке и пустая карта 96×96 под лес.
fn store_world(hall_at: V2) -> World {
    let mut w = World::new(9, Map::open(96, 96), classes());
    w.building_classes = buildings();
    w.start_match(&[0, 1]);
    w.set_bot(0, true);
    w.set_resources(0, [5000; sim::NUM_RESOURCES]);
    for i in 0..18i32 {
        w.spawn(0, 0, V2::from_int(20 + i % 6, 20 + i / 6));
    }
    w.spawn(1, 0, V2::from_int(90, 90));
    let center_class = w
        .building_classes
        .iter()
        .position(|c| c.usage == 3)
        .unwrap() as u16;
    w.place_building_forced(0, center_class, hall_at)
        .expect("ратуша встала");
    w
}

/// Лес в ЯЧЕЙКЕ res-grid `(cx, cy)`: `count` деревьев подряд внутри ячейки
/// (`gc_resgrid_size = 4`, `G:63`). Возвращает первое дерево — цель приказа.
fn forest(w: &mut World, cx: i32, cy: i32, count: i32) -> sim::NodeId {
    let mut first = None;
    for k in 0..count {
        let id = w.spawn_resource_node(RES_WOOD, V2::from_int(cx * 4 + k % 3, cy * 4 + k / 3), 50);
        first.get_or_insert(id);
    }
    first.expect("хотя бы одно дерево")
}

fn unit_id(w: &World, index: u32) -> sim::UnitId {
    sim::UnitId {
        index,
        generation: w.units[index as usize].generation,
    }
}

/// Центр ячейки res-grid — точка, которую функция возвращает
/// (`EAI:537-538`): `(i+0.5)*4`.
fn cell_center(cx: i32, cy: i32) -> V2 {
    V2::from_int(cx * 4 + 2, cy * 4 + 2)
}

/// Прогон до первого РАБОЧЕГО захода (тик 48) с приказом добычи, выданным
/// после инициализации: `workers` крестьян уходят на дерево `node`.
fn run_pass(w: &mut World, workers: &[(sim::NodeId, u32)]) {
    w.step(&[]); // тик 0 — только инициализация (`EAI:3910-3919`)
    let cmds: Vec<sim::Command> = workers
        .iter()
        .map(|(node, u)| sim::Command::Gather {
            units: vec![unit_id(w, *u)],
            node: *node,
        })
        .collect();
    w.step(&cmds);
    for _ in 2..=AI_PERIOD {
        w.step(&[]);
    }
}

/// Точка идеи ратуши — `near` первой стройплощадки (LIFO кладёт ратушу первой).
fn hall_point(w: &World) -> V2 {
    let p = w
        .player(0)
        .ai()
        .projects
        .iter()
        .find(|p| p.role == ai_role::CENTER)
        .expect("идея ратуши");
    p.near
}

/// `EAI:440-541` + `EAI:3300-3305`: точка идеи ратуши — ЦЕНТР найденной ячейки
/// res-grid, а не центроид крестьян.
///
/// `rescount = 6`, `workercount = 2`, ближайший склад в 34 тайлах:
/// `deltadst = min(34-8, 9) = 9`, `factor = (2 + 6/4)*(1 + 9 div 3) = 14 > 12`.
#[test]
fn hall_goes_to_the_best_res_cell() {
    let mut w = store_world(V2::from_int(10, 10));
    let node = forest(&mut w, 10, 5, 6);
    run_pass(&mut w, &[(node, 0), (node, 1)]);
    assert_eq!(hall_point(&w), cell_center(10, 5), "ратуша ушла на лес");
}

/// `gc_ai_MinStoreHouseDist = 9` (`G:482`, гейт `EAI:499` и `EAI:511`): ячейка
/// ближе девяти тайлов к уже существующему складу/ратуше отбрасывается, и
/// точка остаётся центроидом крестьян (`EAI:3307-3311`).
#[test]
fn cell_next_to_a_store_is_rejected() {
    let mut w = store_world(V2::from_int(44, 26)); // 4.5 тайла до центра ячейки
    let node = forest(&mut w, 10, 5, 6);
    run_pass(&mut w, &[(node, 0), (node, 1)]);
    assert_eq!(
        hall_point(&w),
        w.player(0).ai().center,
        "ячейка у склада отброшена — точка осталась центроидом"
    );
}

/// Порог `factor > 12` (`cminfactor`, `EAI:444`, гейт `EAI:517`) — строгий.
/// При `rescount = 4` и двух работниках `factor = (2 + 4/4)*4 = 12` — РОВНО
/// порог, значит ячейка не годится.
#[test]
fn factor_threshold_is_strict() {
    let mut w = store_world(V2::from_int(10, 10));
    let node = forest(&mut w, 10, 5, 4);
    run_pass(&mut w, &[(node, 0), (node, 1)]);
    assert_eq!(
        hall_point(&w),
        w.player(0).ai().center,
        "factor = 12 не больше 12 — места нет"
    );
}

/// Тот же расклад с пятым деревом: `factor = (2 + 5/4)*4 = 13 > 12` — ячейка
/// проходит. Пара к [`factor_threshold_is_strict`] пиннит именно порог, а не
/// сцену.
#[test]
fn factor_just_above_threshold_wins() {
    let mut w = store_world(V2::from_int(10, 10));
    let node = forest(&mut w, 10, 5, 5);
    run_pass(&mut w, &[(node, 0), (node, 1)]);
    assert_eq!(hall_point(&w), cell_center(10, 5), "factor = 13 > 12");
}

/// Ничья по `factor` достаётся ПЕРВОЙ ячейке обхода (`i` снаружи, `j` внутри,
/// `EAI:458-459`; сравнение строгое, `EAI:519`).
///
/// Обе ячейки: 6 деревьев, 2 работника, до склада больше 17 тайлов, то есть
/// `deltadst` упирается в потолок `cdstWeight*3 = 9` (`EAI:514-515`) и
/// `factor = 14` у обеих. Дальняя ячейка НЕ перебивает ближнюю.
#[test]
fn ties_go_to_the_first_cell() {
    let mut w = store_world(V2::from_int(10, 10));
    let near = forest(&mut w, 10, 5, 6);
    let far = forest(&mut w, 12, 5, 6);
    run_pass(&mut w, &[(near, 0), (near, 1), (far, 2), (far, 3)]);
    assert_eq!(
        hall_point(&w),
        cell_center(10, 5),
        "при равном factor побеждает меньший индекс ячейки"
    );
}

/// Мельница местом склада не пользуется вовсе (`EAI:3295`: ветка только для
/// `airole` = `center`/`store`) — её точка остаётся центроидом.
#[test]
fn mill_keeps_the_centroid() {
    let mut w = store_world(V2::from_int(10, 10));
    let node = forest(&mut w, 10, 5, 6);
    run_pass(&mut w, &[(node, 0), (node, 1)]);
    let mill = w
        .player(0)
        .ai()
        .projects
        .iter()
        .find(|p| p.role == ai_role::MILL)
        .expect("идея мельницы");
    assert_eq!(mill.near, w.player(0).ai().center);
}

/// Сцена [`store_world`] со ВТОРЫМ складом за глухой стеной (кирпич N-K67).
///
/// Отличия от [`store_world`]: ячейка (10,5) набирается ДВЕНАДЦАТЬЮ деревьями
/// (см. тесты ниже — так `factor` не зависит от того, какой именно склад дал
/// минимум), а у (42,36) стои́т карман 9×9 тайлов, обведённый непроходимым
/// рельефом: внутри зона есть, но с внешним графом зон она не связана,
/// поэтому `_unit_GetPathDistanceByCoord` из ячейки с лесом отдаёт «пути нет».
///
/// Раскладка складов подобрана так, чтобы тест проверял СЕМАНТИКУ, а не
/// порядок обхода: ратуша (первая запись `storelist`, `EAI:1710`) в (10,10) —
/// ~34 тайла от центра ячейки (42,22), карман — ровно 14, то есть больше
/// порога `gc_ai_MinStoreHouseDist = 9` (`dmscript.global:482`) и заведомо
/// меньше расстояния до ратуши. Значит отсев по прямой (`EAI:491-493`)
/// спрятать недостижимый склад не может ни при каком порядке обхода.
fn store_world_walled_store() -> World {
    let mut map = Map::open(96, 96);
    for t in 38..=46 {
        map.set_blocked(t, 32, true);
        map.set_blocked(t, 40, true);
        map.set_blocked(38, t - 6, true);
        map.set_blocked(46, t - 6, true);
    }
    let mut v: Vec<BuildingClass> = [ai_role::MILL, ai_role::CENTER, ai_role::STORE]
        .iter()
        .map(|r| building(*r, 100))
        .collect();
    v.sort_by(|a, b| a.sid.cmp(&b.sid));
    for b in v.iter_mut() {
        if b.usage == 3 {
            b.produces = vec![ProduceEntry::new(0, 0, 0)];
        }
    }
    let mut w = World::new(9, map, classes());
    w.building_classes = v;
    w.start_match(&[0, 1]);
    w.set_bot(0, true);
    w.set_resources(0, [5000; sim::NUM_RESOURCES]);
    for i in 0..18i32 {
        w.spawn(0, 0, V2::from_int(20 + i % 6, 20 + i / 6));
    }
    w.spawn(1, 0, V2::from_int(90, 90));
    w.place_building_forced(0, class_of(&w, ai_role::CENTER), V2::from_int(10, 10))
        .expect("ратуша встала");
    w.place_building_forced(0, class_of(&w, ai_role::STORE), V2::from_int(42, 36))
        .expect("склад встал в карман");
    w
}

/// `EAI:495-502`: склад, до которого НЕТ ПУТИ, выбрасывает ВСЮ ячейку
/// ресурсов, а не пропускается.
///
/// Движок отдаёт неположительное (решение владельца 2026-08-26; единственная
/// явная проверка результата в скриптах — `if TopologyGetPathDistance(...) > 0`,
/// `ai.script:2382`), а `mindst := dst` (`EAI:498`) идёт ДО порога
/// (`EAI:499`), поэтому сентинел проваливает `dst <= 9` и даёт
/// `bskip := True` (`EAI:501`).
///
/// Двенадцать деревьев и два работника: `weight = 2 + 12/4 = 5`, до ратуши
/// ~34 → `deltadst` в потолке 9 → `factor = 5*4 = 20 > 12`. Пропусти мы
/// недостижимый склад — точка ратуши ушла бы на лес; по букве оригинала
/// ячейка снимается и точка остаётся центроидом.
#[test]
fn unreachable_store_drops_the_whole_cell() {
    let mut w = store_world_walled_store();
    let node = forest(&mut w, 10, 5, 12);
    run_pass(&mut w, &[(node, 0), (node, 1)]);
    assert_eq!(
        hall_point(&w),
        w.player(0).ai().center,
        "недостижимый склад снял ячейку целиком — точка осталась центроидом"
    );
}

/// Тот же карман, но склад в нём ДОСТИЖИМ (стена разомкнута): пара к
/// предыдущему тесту — ячейку снимает именно недостижимость, а не само
/// присутствие второго склада в 14 тайлах.
///
/// Здесь `mindst` — путевая дистанция до кармана, не меньше прямой (14), то
/// есть `deltadst >= 6` и `factor >= 5*3 = 15 > 12` при любом обходе стены:
/// вердикт от точной длины пути не зависит.
#[test]
fn a_reachable_far_store_keeps_the_cell() {
    let mut w = store_world_walled_store();
    // Ворота в кармане: одна снятая плитка возвращает зону в общий граф.
    w.map.set_blocked(42, 32, false);
    let node = forest(&mut w, 10, 5, 12);
    run_pass(&mut w, &[(node, 0), (node, 1)]);
    assert_eq!(
        hall_point(&w),
        cell_center(10, 5),
        "путь до склада есть — ячейка играет по общему правилу"
    );
}

// ---- лестница застройки дальше строки 1 (кирпич N-K32) --------------------

/// Сцена под §5.5: у нации есть ВСЕ здания ранних строк лестницы, казна
/// большая, мельница и ратуша уже стоят достроенными (значит эра дерева и
/// `centercount = 1`).
fn ladder_world() -> World {
    let roles = [
        ai_role::MILL,
        ai_role::CENTER,
        ai_role::MARKET,
        ai_role::SMITH,
        ai_role::BA17,
        ai_role::STORE,
    ];
    let mut v: Vec<BuildingClass> = roles.iter().map(|r| building(*r, 10)).collect();
    v.sort_by(|a, b| a.sid.cmp(&b.sid));
    for b in v.iter_mut() {
        if b.usage == 3 {
            b.produces = vec![ProduceEntry::new(0, 0, 0)];
        }
    }
    let mut w = World::new(11, Map::open(96, 96), classes());
    w.building_classes = v;
    w.start_match(&[0, 1]);
    w.set_bot(0, true);
    w.set_resources(0, [50_000; sim::NUM_RESOURCES]);
    for i in 0..18i32 {
        w.spawn(0, 0, V2::from_int(20 + i % 6, 20 + i / 6));
    }
    w.spawn(1, 0, V2::from_int(90, 90));
    w
}

/// Индекс класса-здания с ролью `role`.
fn class_of(w: &World, role: u8) -> u16 {
    let sid = sid_of(role);
    w.building_classes
        .iter()
        .position(|c| c.sid == sid)
        .unwrap_or_else(|| panic!("класс роли {role} не собран")) as u16
}

/// §5.5, строки 1, 6, 7 и 12: в эре дерева при одной ратуше бот за ОДИН заход
/// заводит ратушу (`EAI:2700-2702`), рынок (`EAI:2703`), кузницу (`EAI:2747`),
/// казарму (`EAI:2758`) и склад (`EAI:2842`), и по LIFO (`EAI:3273`) первым в
/// работу уходит склад — идея последней строки.
#[test]
fn wood_era_ladder_lays_smith_barracks_and_store() {
    let mut w = ladder_world();
    // Мельница и ратуша достроены руками: стройка крестьянами — не про этот тест.
    w.place_building_forced(0, class_of(&w, ai_role::MILL), V2::from_int(60, 60));
    w.place_building_forced(0, class_of(&w, ai_role::CENTER), V2::from_int(70, 60));
    for _ in 0..=AI_PERIOD {
        w.step(&[]);
    }
    assert_eq!(w.player(0).ai().era, 1, "мельница стоит — эра дерева");
    let got: Vec<u8> = w.player(0).ai().projects.iter().map(|p| p.role).collect();
    assert_eq!(
        got,
        vec![
            ai_role::STORE,
            ai_role::BA17,
            ai_role::SMITH,
            ai_role::MARKET,
            ai_role::CENTER,
        ],
        "порядок LIFO: последняя строка лестницы разбирается первой"
    );
}

/// §5.5, строка 12 (`EAI:2830-2843`): пока `numstore = 0`, цель склада — 1, и
/// второй склад бот не просит.
#[test]
fn second_storehouse_waits_for_workers_on_wood_and_stone() {
    let mut w = ladder_world();
    w.place_building_forced(0, class_of(&w, ai_role::MILL), V2::from_int(60, 60));
    w.place_building_forced(0, class_of(&w, ai_role::CENTER), V2::from_int(70, 60));
    w.place_building_forced(0, class_of(&w, ai_role::STORE), V2::from_int(80, 60));
    for _ in 0..=AI_PERIOD {
        w.step(&[]);
    }
    assert!(
        !w.player(0)
            .ai()
            .projects
            .iter()
            .any(|p| p.role == ai_role::STORE),
        "склад уже стоит, а работников на дереве и камне нет — цель 1 закрыта"
    );
}
