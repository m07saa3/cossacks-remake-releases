//! Мирное время (`sim.peacetime`), спека `match-options.md` §2 и §10.
//!
//! Правило территориальное: карта делится на владения по стартовым точкам
//! ([`sim::territory`]), на своей земле юнит воюет как обычно и убивает
//! зашедшего с одного попадания, на чужой — не видит никого. Мир БЕЗ
//! территорий (сетка пуста — партия поднята не через `start::deploy`) идёт по
//! букве оригинала: пустая сетка = вся карта ничейная = обычная война, и
//! перемирие не защищает никого, кроме приказа «атаковать объект»
//! (miscext.script:843 — единственный запрет без географии). Срез «агрессии
//! нет совсем» снят кирпичом N-K24.
//! Разбор — docs/design/m5-economy-frame.md §4.

use sim::building::{BuildingClass, Footprint, USAGE_CENTER, USAGE_MINE};
use sim::class::USAGE_PEASANT;
use sim::construction::FOUNDATION_HP;
use sim::economy::{PORTION, RES_FOOD, RES_GOLD, RES_WOOD};
use sim::scenario::{self, CLASS_PIKEMAN};
use sim::{Command, Fx, Map, UnitClass, World, V2};

fn ratio(n: i32, d: i32) -> Fx {
    Fx::from_num(n) / Fx::from_num(d)
}

fn tenths(x: i32, y: i32) -> V2 {
    V2::new(ratio(x, 10), ratio(y, 10))
}

/// Объявленная партия с включённым мирным временем (`code` — опция 0..11).
///
/// Каждому слоту даётся ДОСТРОЕННАЯ ратуша: иначе игрок с горсткой боевых и
/// без крестьян считается проигравшим, и фаза добивания сносит дуэлянтов
/// раньше, чем мы успеем проверить мирное время (victory.rs §2.1).
fn match_world(code: u8) -> World {
    let mut center = BuildingClass::simple("center", 5_000, Footprint::rect(4, 4));
    center.usage = USAGE_CENTER;
    let mut w = World::new(1, Map::open(48, 48), scenario::m1_classes())
        .with_building_classes(vec![center]);
    // Слоты 0 и 1 в команде 0 = каждый сам за себя, взаимные враги.
    w.start_match(&[0, 1]);
    w.set_peacetime_option(code);
    w.place_building_forced(0, 0, V2::new(Fx::from_num(30), Fx::from_num(30)));
    w.place_building_forced(1, 0, V2::new(Fx::from_num(40), Fx::from_num(40)));
    w
}

/// Та же партия, но с ЗАСЕЯННЫМИ территориями: точки в ячейках (1,5) и (10,5)
/// карты 48×48 (12×12 ячеек) делят её по `x = 24` — слева земля игрока 0,
/// справа игрока 1. Ратуши стоят каждая на своей половине.
fn territorial(code: u8) -> World {
    let mut center = BuildingClass::simple("center", 5_000, Footprint::rect(4, 4));
    center.usage = USAGE_CENTER;
    let mut w = World::new(1, Map::open(48, 48), scenario::m1_classes())
        .with_building_classes(vec![center]);
    w.start_match(&[0, 1]);
    w.set_peacetime_option(code);
    w.place_building_forced(0, 0, V2::from_int(8, 22));
    w.place_building_forced(1, 0, V2::from_int(40, 22));
    w.fill_territory(&[(V2::from_int(6, 22), 0), (V2::from_int(42, 22), 1)]);
    assert_eq!(w.territory().owner_at(V2::from_int(23, 22)), Some(0));
    assert_eq!(w.territory().owner_at(V2::from_int(25, 22)), Some(1));
    w
}

/// Дуэль пикинёров в упор, оба на attack-move «на месте».
fn duel(w: &mut World) -> (sim::UnitId, sim::UnitId) {
    duel_at(w, tenths(50, 50), tenths(57, 50))
}

/// Та же дуэль, но в заданных точках: в территориальном мире важно, по какую
/// сторону границы стои́т каждый.
fn duel_at(w: &mut World, pa: V2, pb: V2) -> (sim::UnitId, sim::UnitId) {
    let a = w.spawn(0, CLASS_PIKEMAN, pa);
    let b = w.spawn(1, CLASS_PIKEMAN, pb);
    let cmds = vec![
        Command::Move {
            units: vec![a],
            goal: pa,
            attack: true,
            dir: V2::ZERO,
        },
        Command::Move {
            units: vec![b],
            goal: pb,
            attack: true,
            dir: V2::ZERO,
        },
    ];
    w.step(cmds.as_slice());
    (a, b)
}

/// Предикат `peace_mode`: только в объявленной партии, только до истечения.
#[test]
fn peace_mode_predicate_boundaries() {
    // Песочница: мирного времени нет, даже с опцией.
    let mut sb = World::new(1, Map::open(16, 16), Vec::new());
    sb.set_peacetime_option(11);
    assert!(!sb.peace_mode(), "в песочнице рамки матча нет");

    // Опция 0 (нет мирного времени) — предикат ложь всегда.
    let mut w0 = match_world(0);
    assert!(!w0.peace_mode());
    let _ = &mut w0;

    // Опция 11 (15 мин = 18000 тиков): мир до истечения.
    let w = match_world(11);
    assert!(w.peace_mode(), "тик 0 < 18000");
    assert_eq!(w.peacetime_ticks(), 18_000);
}

/// **Мир без территорий: перемирие не защищает никого** (N-K24, по букве).
///
/// Сетка пуста, значит вся карта ничейная (`FillOwnerMap` кладёт `owner := −1`
/// во все ячейки, dogenerate.inc:1377, и без стартовых точек так и оставляет).
/// Ничейная ячейка годится для поиска обоим (`owner < 0`, misc.script:2424) и
/// «чужая» обоим (`−1 <> pl`, unit.script:11624), поэтому срабатывает ветка
/// `myEnemy and trgEnemy → bPeaceSkip := False` (miscext2.script:311-312) —
/// обычный бой при взведённом `gbool_peacemode`.
#[test]
fn peace_without_territories_does_not_protect_anybody() {
    let mut w = match_world(1); // 10 минут
    let (a, b) = duel(&mut w);
    let full = w.unit(a).unwrap().hp;
    for _ in 0..200 {
        w.step(&[]);
    }
    assert!(w.peace_mode(), "перемирие ещё идёт");
    let hurt = w.unit(a).is_none_or(|u| u.hp < full) || w.unit(b).is_none_or(|u| u.hp < full);
    assert!(hurt, "на ничейной карте бой идёт по обычным правилам");
}

/// Территориальный мир: через границу автопоиск не запускается — соседи стоят
/// целыми, цель не назначается (гейт своей ячейки unit.script:5148 и ячейки
/// кандидата :5171).
#[test]
fn peace_blocks_auto_combat_across_the_border() {
    let mut w = territorial(1); // 10 минут
    let (a, b) = duel_at(&mut w, tenths(235, 220), tenths(245, 220));
    for _ in 0..200 {
        w.step(&[]);
    }
    assert_eq!(w.unit(a).unwrap().hp, 90, "атакующий не бил");
    assert_eq!(w.unit(b).unwrap().hp, 90, "цель цела");
    assert!(w.unit(a).unwrap().chase.is_none(), "цель не назначена");
    assert!(w.unit(b).unwrap().chase.is_none());
}

/// Приказ «атаковать», выданный В мирное время, ДЕРЖИТСЯ (не находит цели) и
/// исполняется в момент истечения. Проверяем сам переход `peacemode → бой`.
#[test]
fn attack_order_is_held_then_executed_at_expiry() {
    // Опция 1 = 10 минут = 12000 тиков — минимальное ненулевое мирное время.
    // Мир ТЕРРИТОРИАЛЬНЫЙ, пара — по разные стороны границы: иначе цель успела
    // бы ответить автопоиском (на ничейной карте перемирие никого не держит).
    let mut w = territorial(1);
    let a = w.spawn(0, CLASS_PIKEMAN, tenths(235, 220));
    let b = w.spawn(1, CLASS_PIKEMAN, tenths(245, 220));
    // Явный приказ атаковать цель — в упор, в пределах пики.
    w.step(&[Command::Attack {
        units: vec![a],
        target: b.into(),
    }]);
    // До истечения приказ висит, но цели нет и урона нет.
    for _ in 0..50 {
        w.step(&[]);
    }
    assert!(w.peace_mode(), "всё ещё мир");
    assert_eq!(w.unit(b).unwrap().hp, 90, "в мирное время урона нет");
    assert!(w.unit(a).unwrap().chase.is_none(), "цель ещё не назначена");

    // Доводим до истечения (тик 12000) плюс несколько тиков боя: цель за
    // границей, в тайле от пики, поэтому первому удару предшествует сближение.
    let peace = w.peacetime_ticks();
    while w.tick < peace + 40 {
        w.step(&[]);
    }
    assert!(!w.peace_mode(), "мирное время снято");
    assert!(
        w.unit(b).unwrap().hp < 90,
        "приказ атаки исполнился, как только мир кончился"
    );
}

/// Круг 2 пакета N-K5: **часы самопоиска тикают и в мирное время**.
///
/// В оригинале `lastsearchenemy := gametime + uniqrnd*0.15 + 0.3`
/// (`units/unit.inc/nothing.inc:177`) переписывается ВЫШЕ мирного гейта
/// (`:181`), поэтому за перемирие армия расфазируется. Если заморозить часы,
/// все юниты «проснутся» одним тиком — синхронный залп на первом же боевом
/// тике и пик бюджета. Проверяем наблюдаемо: за 200 тиков перемирия счётчики
/// двух юнитов с разным `uniqrnd` разошлись, и оба остались в пределах
/// периода (максимум 10 тиков) и продолжают меняться каждый тик.
///
/// Расфазировка как таковая — следствие РАЗНЫХ периодов (6/8/10 по `uniqrnd`),
/// поэтому два юнита с одинаковым периодом останутся в такт; проверяем не её,
/// а сам факт хода часов.
#[test]
fn peace_keeps_the_search_clock_running() {
    let mut w = territorial(1); // 10 минут мира, пара по разные стороны границы
    let (a, b) = duel_at(&mut w, tenths(235, 220), tenths(245, 220));
    for _ in 0..200 {
        w.step(&[]);
    }
    assert!(w.peace_mode(), "перемирие ещё идёт");
    let (ta, tb) = (
        w.unit(a).unwrap().search_timer,
        w.unit(b).unwrap().search_timer,
    );
    assert!(
        ta < 10 && tb < 10,
        "счётчик не заморожен и лежит внутри периода: {ta}/{tb}"
    );
    w.step(&[]);
    let ta2 = w.unit(a).unwrap().search_timer;
    assert_ne!(ta, ta2, "за тик перемирия счётчик обязан сдвинуться");
}

// ---- Территориальное правило (спека §2.4, §10.3-10.5) ----------------------

/// Зашедший на чужую землю ЧУЖАК гибнет от одного попадания хозяина, а сам не
/// видит никого: гейт своей ячейки (`_misc_IsCorrectScanCellOwner`,
/// unit.script:5148) плюс ветка «цель на чужой» правила урона
/// (miscext2.script:321-322).
#[test]
fn the_intruder_dies_and_never_sees_the_defender() {
    let mut w = territorial(1);
    // Оба на земле игрока 1: `a` — в гостях, `b` — дома, в упор друг к другу.
    let a = w.spawn(0, CLASS_PIKEMAN, tenths(250, 220));
    let b = w.spawn(1, CLASS_PIKEMAN, tenths(260, 220));
    let full = w.unit(b).unwrap().hp;
    for _ in 0..40 {
        w.step(&[]);
    }
    assert!(w.peace_mode(), "перемирие ещё идёт");
    assert!(
        w.unit(a).is_none() || w.unit(a).unwrap().hp <= 0,
        "чужак убит защитником с одного попадания"
    );
    assert_eq!(w.unit(b).unwrap().hp, full, "защитник цел");
}

/// Через границу воевать нельзя: два юнита, каждый на СВОЕЙ земле, в упор друг
/// к другу, за сорок тиков не наносят друг другу ничего — цель в чужой ячейке
/// не ищется (unit.script:5171), а выстрел через границу убил бы стрелявшего
/// (miscext2.script:305-309).
#[test]
fn nobody_shoots_across_the_border() {
    let mut w = territorial(1);
    let a = w.spawn(0, CLASS_PIKEMAN, tenths(235, 220));
    let b = w.spawn(1, CLASS_PIKEMAN, tenths(245, 220));
    let (fa, fb) = (w.unit(a).unwrap().hp, w.unit(b).unwrap().hp);
    for _ in 0..40 {
        w.step(&[]);
    }
    assert_eq!(w.unit(a).unwrap().hp, fa, "стрелявших нет");
    assert_eq!(w.unit(b).unwrap().hp, fb);
    assert!(
        w.unit(a).unwrap().chase.is_none(),
        "цель за границей не ищется"
    );
    assert!(w.unit(b).unwrap().chase.is_none());
}

/// В НИЧЕЙНОЙ зоне (незанятая стартовая точка, `owner = −1`) идёт обычный бой:
/// поиск там разрешён обоим (`owner < 0`, misc.script:2424), и урон проходит,
/// потому что ничейная клетка «чужая» обоим (unit.script:11624).
#[test]
fn no_mans_land_is_a_normal_battlefield() {
    let mut center = BuildingClass::simple("center", 5_000, Footprint::rect(4, 4));
    center.usage = USAGE_CENTER;
    let mut w = World::new(1, Map::open(48, 48), scenario::m1_classes())
        .with_building_classes(vec![center]);
    w.start_match(&[0, 1]);
    w.set_peacetime_option(1);
    w.place_building_forced(0, 0, V2::from_int(8, 22));
    w.place_building_forced(1, 0, V2::from_int(40, 22));
    // Третья точка НИКЕМ не занята — вокруг неё ничейная зона.
    w.fill_territory(&[
        (V2::from_int(6, 6), 0),
        (V2::from_int(42, 6), 1),
        (V2::from_int(24, 42), sim::territory::NOBODY),
    ]);
    let middle = V2::from_int(24, 42);
    assert_eq!(w.territory().owner_at(middle), Some(sim::territory::NOBODY));
    let a = w.spawn(0, CLASS_PIKEMAN, tenths(238, 420));
    let b = w.spawn(1, CLASS_PIKEMAN, tenths(245, 420));
    let full = w.unit(b).unwrap().hp;
    for _ in 0..40 {
        w.step(&[]);
    }
    let hurt = w.unit(a).is_none_or(|u| u.hp < full) || w.unit(b).is_none_or(|u| u.hp < full);
    assert!(hurt, "в ничейной зоне бой идёт по обычным правилам");
}

/// Истечение перемирия возвращает обычную войну: та же пара «каждый у себя»,
/// что молчала сорок тиков, после `peacetime` дерётся (nothing.inc:658-660).
#[test]
fn expiry_restores_normal_war_across_the_border() {
    let mut w = territorial(1); // 10 минут = 12 000 тиков
    let a = w.spawn(0, CLASS_PIKEMAN, tenths(235, 220));
    let b = w.spawn(1, CLASS_PIKEMAN, tenths(245, 220));
    let full = w.unit(b).unwrap().hp;
    let peace = w.peacetime_ticks();
    while w.tick < peace + 40 {
        w.step(&[]);
    }
    assert!(!w.peace_mode(), "перемирие снято");
    let fighting = w.unit(a).is_none_or(|u| u.hp < full) || w.unit(b).is_none_or(|u| u.hp < full);
    assert!(fighting, "после перемирия соседи дерутся");
}

// ---- §10.8: перемирие НЕ мешает мирным делам -------------------------------
//
// Полный grep по `gbool_peacemode` (спека §2.4, абзац «Чего перемирие НЕ
// запрещает») не даёт ни одного места, где мирное время трогало бы добычу,
// стройку или торговлю. Обе проверки места под здание закомментированы в самом
// оригинале — onmousedown.inc:220-226 (шахта) и miscext2.script:1105-1120
// (превью), — то есть строить можно даже на ЧУЖОЙ земле. Ядро уже ведёт себя
// так; тесты ниже это ПРИБИВАЮТ, чтобы регресс не прошёл молча.

/// Крестьянин: тот же класс m1, но с `usage = gc_obj_usage_peasant`
/// (dmscript.global:330) — без него ни стройки, ни добычи.
const CLASS_PEASANT: u16 = 0;
/// Ратуша (usage `center`), склад, рынок, дом — индексы классов зданий.
const CLASS_CENTER: u16 = 0;
const CLASS_STORE: u16 = 1;
const CLASS_MARKET: u16 = 2;
const CLASS_HOUSE: u16 = 3;
const CLASS_MINE: u16 = 4;

fn peasant_classes() -> Vec<UnitClass> {
    let mut cs = scenario::m1_classes();
    let mut peasant = cs[0].clone();
    peasant.sid = "peaaus".into();
    peasant.usage = USAGE_PEASANT;
    peasant.weapon = None;
    cs.insert(0, peasant);
    cs
}

fn economy_building_classes() -> Vec<BuildingClass> {
    let mut center = BuildingClass::simple("center", 5_000, Footprint::rect(4, 4));
    center.usage = USAGE_CENTER;
    // `eursto` принимает дерево и камень (unit.script:2205-2209).
    let mut store = BuildingClass::simple("eursto", 10_000, Footprint::rect(2, 2));
    store.resource_base[RES_WOOD as usize] = true;
    store.clearance = 0;
    // `eurmar`: `objprop.bmarket := True` (unit.script:2193), цена unit.script:2192.
    let mut market = BuildingClass::simple("eurmar", 4_000, Footprint::rect(4, 4));
    market.bmarket = true;
    market.price = [0, 450, 0, 0, 0, 0];
    // `aushou` (unit.script:2403): цена 0/100/100, buildtime 100 → 625 тиков.
    let mut house = BuildingClass::simple("aushou", 4_000, Footprint::rect(3, 3));
    house.price = [0, 100, 100, 0, 0, 0];
    house.buildtime = 100;
    house.build_ticks = 625;
    house.cost_percent = 10_400;
    // `eurgol` (unit.script:2311-2323): usage 7, peasantabsorber 5,
    // produce[gold] 13 — та же шахта, что в tests/mines_fields.rs.
    let mut mine = BuildingClass::simple("eurgol", 2_500, Footprint::rect(2, 2));
    mine.usage = USAGE_MINE;
    mine.peasant_absorber = 5;
    mine.produce[RES_GOLD as usize] = 13;
    mine.exit_delay_ticks = 10;
    mine.clearance = 0;
    vec![center, store, market, house, mine]
}

/// Объявленная партия с ЗАСЕЯННЫМИ территориями (как [`territorial`]) и
/// экономическими классами. Мирное время — код 5 (60 минут = 72 000 тиков):
/// длиннее гейта союзной торговли (15 минут), чтобы оба условия держались
/// одновременно.
fn economy_peace(code: u8) -> World {
    let mut w = World::new(23, Map::open(48, 48), peasant_classes())
        .with_building_classes(economy_building_classes());
    w.start_match(&[0, 1]);
    w.set_peacetime_option(code);
    w.place_building_forced(0, CLASS_CENTER, V2::from_int(8, 22));
    w.place_building_forced(1, CLASS_CENTER, V2::from_int(40, 22));
    w.fill_territory(&[(V2::from_int(6, 22), 0), (V2::from_int(42, 22), 1)]);
    assert_eq!(w.territory().owner_at(V2::from_int(34, 22)), Some(1));
    w
}

/// Добыча под перемирием идёт как обычно, и даже на ЧУЖОЙ земле: полная ходка
/// за деревом приносит ровно порцию (`gc_obj_resource_portion_wood = 28`,
/// dmscript.global:805). Гейт
/// `_misc_IsCorrectScanCellOwner` стоит только в поиске ВРАГА
/// (misc.script:2422-2425), поиска ресурса он не касается.
#[test]
fn peace_does_not_block_gathering() {
    let mut w = economy_peace(5);
    w.set_resources(0, [0; 6]);
    // Склад, дерево и крестьянин игрока 0 — в правой половине, то есть на
    // территории игрока 1.
    w.place_building_forced(0, CLASS_STORE, Map::tile_center(30, 22));
    let node = w.spawn_resource_node(RES_WOOD, Map::tile_center(34, 22), 1_000);
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(33, 22));
    w.step(&[Command::Gather {
        units: vec![p],
        node,
    }]);

    let mut delivered = 0;
    for _ in 0..1_500 {
        w.step(&[]);
        delivered = w.resources(0)[RES_WOOD as usize];
        if delivered > 0 {
            break;
        }
    }
    assert!(w.peace_mode(), "перемирие всё ещё идёт");
    assert_eq!(
        delivered, PORTION[RES_WOOD as usize],
        "ходка под перемирием обязана принести ту же порцию"
    );
    assert!(
        w.node(node).unwrap().hits < 1_000,
        "запас дерева убыл — удары шли"
    );
}

/// Стройка под перемирием разрешена, и тоже на чужой земле: обе проверки
/// места в оригинале ЗАКОММЕНТИРОВАНЫ (onmousedown.inc:220-226,
/// miscext2.script:1105-1120). Фундамент встаёт, цена списывается, hp растёт.
#[test]
fn peace_does_not_block_construction() {
    let mut w = economy_peace(5);
    w.set_resources(0, [0, 10_000, 10_000, 0, 0, 0]);
    let pos = Map::tile_center(32, 26);
    assert_eq!(
        w.territory().owner_at(pos),
        Some(1),
        "строим на территории соседа"
    );
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(30, 26));
    w.step(&[Command::Construct {
        owner: 0,
        class: CLASS_HOUSE,
        pos,
        builders: vec![p],
    }]);
    let (i, b) = w
        .buildings
        .iter()
        .enumerate()
        .find(|(_, b)| b.alive && b.class == CLASS_HOUSE)
        .expect("фундамент под перемирием обязан появиться");
    let id = sim::BuildingId {
        index: i as u32,
        generation: b.generation,
    };
    assert_eq!(w.building(id).unwrap().hp, FOUNDATION_HP);
    assert_eq!(
        w.resources(0)[RES_WOOD as usize],
        9_900,
        "цена списана целиком (player.script:1490-1499)"
    );
    for _ in 0..600 {
        w.step(&[]);
    }
    assert!(w.peace_mode(), "перемирие всё ещё идёт");
    assert!(
        w.building(id).unwrap().hp > FOUNDATION_HP,
        "крестьянин стучал молотком: hp = {}",
        w.building(id).unwrap().hp
    );
}

/// ШАХТА — тот самый случай, про который закомментированные проверки места
/// оригинала (onmousedown.inc:220-226 — «нельзя строить шахту на чужой земле»,
/// miscext2.script:1105-1120 — то же в превью): под перемирием она встаёт
/// ПРЯМО НА ЗАЛЕЖЬ и НА ЧУЖОЙ ЗЕМЛЕ и работает — крестьянин внутри даёт
/// `produce * 32/250` золота в тик (unit.script:3028-3029, §13.2 спеки шахт).
#[test]
fn peace_does_not_block_a_mine_on_foreign_land() {
    let mut w = economy_peace(5);
    w.set_resources(0, [0; 6]);
    let deposit = Map::tile_center(34, 26);
    assert_eq!(
        w.territory().owner_at(deposit),
        Some(1),
        "залежь на территории соседа"
    );
    w.spawn_resource_node(RES_GOLD, deposit, 1_000_000);
    let m = w
        .place_building(0, CLASS_MINE, deposit)
        .expect("шахта под перемирием обязана встать на залежь чужой земли");
    // Крестьянин уже внутри — меряем доход, а не дорогу (как mines_fields.rs).
    let p = w.spawn(0, CLASS_PEASANT, deposit);
    w.units[p.index as usize].inside = Some(m);
    w.buildings[m.index as usize].inside.push(p);
    for _ in 0..250 {
        w.step(&[]);
    }
    assert!(w.peace_mode(), "перемирие всё ещё идёт");
    assert_eq!(
        w.resources(0)[RES_GOLD as usize],
        20,
        "floor(13*32*12.5/250) за 250 тиков — как без всякого перемирия"
    );
}

/// Рынок под перемирием торгует по обычному курсу: продажа 100 000 еды за
/// золото даёт те же 8 000, что и в `market::trade_moves_prices_exactly_as_res_script`
/// (res.script:311-316). Ни одной ссылки на `gbool_peacemode` в res.script нет.
#[test]
fn peace_does_not_block_market_trade() {
    let mut w = economy_peace(5);
    w.set_resources(0, [1_000_000, 0, 0, 0, 0, 0]);
    let mar = w
        .place_building_forced(0, CLASS_MARKET, Map::tile_center(12, 30))
        .expect("рынок встал");
    w.step(&[Command::Trade {
        market: mar,
        sell: RES_FOOD,
        buy: RES_GOLD,
        amount: 100_000,
    }]);
    assert!(w.peace_mode(), "перемирие всё ещё идёт");
    assert_eq!(w.resources(0)[RES_GOLD as usize], 8_000);
    assert_eq!(w.resources(0)[RES_FOOD as usize], 900_000);
}

/// Передача ресурсов союзнику под перемирием проходит целиком: гейтов у
/// `WriteTradeResources` два — 15 игровых минут и наличие союзника
/// (showmenu.inc:92-95), и мирное время в них не входит.
#[test]
fn peace_does_not_block_ally_trade() {
    let mut w = World::new(24, Map::open(48, 48), Vec::new())
        .with_building_classes(economy_building_classes());
    w.set_teams(&[1, 1]);
    w.start_match(&[0, 1]);
    // Код 5 = 60 минут = 72 000 тиков: гейт торговли (18 000) внутри перемирия.
    w.set_peacetime_option(5);
    w.tick = sim::ally_trade::DELAY_TICKS + 1;
    w.set_resources(0, [0, 0, 0, 400, 0, 0]);
    w.step(&[Command::TransferResources {
        from: 0,
        to: 1,
        res: RES_GOLD,
        amount: 300,
    }]);
    assert!(w.peace_mode(), "перемирие всё ещё идёт");
    // Полученное доезжает до тратимой казны на ближайшем `WriteRes`
    // (`writeres.inc:87-91`, `sim::treasury`) — тик спустя, не сразу.
    w.step(&[]);
    assert_eq!(w.resources(0)[RES_GOLD as usize], 100);
    assert_eq!(w.resources(1)[RES_GOLD as usize], 300);
    assert_eq!(
        w.stat(0).res_total[RES_GOLD as usize],
        0,
        "перевод союзнику в «добыто» не идёт (ally-trade-not-in-restotal)"
    );
}
