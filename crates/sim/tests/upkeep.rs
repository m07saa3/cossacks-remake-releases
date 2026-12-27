//! Содержание армии: отток ресурсов, голод, бунт (`sim.consume-famine`).
//! Спека — docs/spec/consume-famine.md, сценарии §10.

use sim::building::{BuildingClass, Footprint, USAGE_MINE};
use sim::class::{UnitClass, NUM_KINDS, NUM_RESOURCES};
use sim::economy::{RES_FOOD, RES_GOLD, RES_STONE, RES_WOOD};
use sim::fx::{Fx, V2};
use sim::production::COST_PERCENT_BASE;
use sim::{Map, Victory, World};

const EATER: u16 = 0; // ест еду, содержания в золоте нет
const MERC: u16 = 1; // наёмник: bnohungry, consume[gold], bmercenary
const PEASANT: u16 = 2; // крестьянин: ест еду, интервал 135 мс
const GOLDSLOW: u16 = 3; // тратит золото МЕДЛЕННО, не наёмник (для порогов флага)
const SHIPMERC: u16 = 4; // наёмник с корабельным кадансом 60 мс (battleship)
const BIGEATER: u16 = 5; // ест ровно столько, сколько даёт шахта (порядок тика)
const STONEEATER: u16 = 6; // ест камень и дерево — ресурсы БЕЗ флага
const OFFICER: u16 = 7; // офицер: 60 золота содержания, bturnoff, НЕ bnohungry
const DRUMMER: u16 = 8; // барабанщик: содержания нет, bturnoff, НЕ bnohungry

/// Класс юнита с заданным содержанием и признаками голода/наёмника.
fn class(
    sid: &str,
    consume: [i64; NUM_RESOURCES],
    nohungry: bool,
    mercenary: bool,
    sm_interval_ms: u16,
) -> UnitClass {
    UnitClass {
        sid: sid.into(),
        maxhp: 100,
        speed: Fx::ONE,
        radius: Fx::ONE / 4,
        protection: [0; NUM_KINDS],
        price: [0; NUM_RESOURCES],
        weapon: None,
        weapons: Vec::new(),
        search_min: None,
        build_ticks: 0,
        cost_percent: COST_PERCENT_BASE,
        fishing: Default::default(),
        mercenary,
        // usage = peasant, чтобы игрок оставался «в игре» при малом населении
        // (victory: жив, если есть крестьянин; иначе фаза добивания снесла бы
        // тестовую армию раньше, чем её доест голод). На содержание usage не
        // влияет.
        usage: sim::class::USAGE_PEASANT,
        aiforce: 0,
        unit_lock: 0,
        shield: 0,
        material: sim::class::MATERIAL_BODY,
        kmask: 0,
        artind: sim::access::ARTIND_NONE,
        turn_step: Fx::from_num(11125) / 1000,
        move_turn_step: Fx::from_num(11125) / 1000,
        move_step_interval_ms: 25,
        bcapture: false,
        bartprepare: false,
        shot_cost: [0; NUM_RESOURCES],
        bturnoff: false,
        score: 10,
        vision: 0,
        consume,
        nohungry,
        bpriest: false,
        sm_interval_ms,
        media: sim::class::MEDIA_LAND,
        show_delay: false,
        transport: 0,
        exit_delay_ticks: 0,
        shot_direction: false,
        shot_sectors: 0,
        explradius: sim::fx::Fx::ZERO,
        explmedia: sim::class::EXPLMEDIA_DEFAULT,
        exit_points: Vec::new(),
        custom_aabb: None,
    }
}

fn classes() -> Vec<UnitClass> {
    vec![
        // Мушкетёр: 30 еды базой (nohungry=false), своего consume нет.
        class("eater", [0; NUM_RESOURCES], false, false, 100),
        // Наёмник: bnohungry (еды не ест), consume[gold]=400 (быстро копит,
        // как орудие — unit.script:1718), bmercenary.
        class("merc", [0, 0, 0, 400, 0, 0], true, true, 100),
        // Крестьянин: 30 базой + 32 своего = 62 еды, интервал 135 мс.
        class("peasant", [32, 0, 0, 0, 0, 0], false, false, 135),
        // Медленный потребитель золота (4/тик, как наёмник lightinfantrydip,
        // unit.script:729), но НЕ mercenary — не уходит в бунт. Расход мал,
        // поэтому за один тик value = 0, и порог гашения флага губит хвост,
        // а не списание.
        class("goldslow", [0, 0, 0, 4, 0, 0], true, false, 100),
        // Корабельный наёмник: `battleship` — единственный `bmercenary` с
        // интервалом стейт-машины 60 мс (battleship.prop:43-44,
        // unit.script:2008-2009), спека §7.4.
        class("shipmerc", [0, 0, 0, 400, 0, 0], true, true, 60),
        // Едок под тест порядка тика: 980 своих + 30 базовых + 30 базовых
        // крестьянина в шахте = 1040 еды, ровно доход шахты 13 (см.
        // income_covering_consume_never_lets_famine_in).
        class("bigeater", [980, 0, 0, 0, 0, 0], false, false, 100),
        // Стены: камень и дерево (`consume[2]`, `consume[3]` зданий,
        // unit.script:2287-2296). Флага для них не предусмотрено.
        class("stoneeater", [0, 500, 500, 0, 0, 0], true, false, 100),
        officer_class(),
        drummer_class(),
    ]
}

/// Офицер XVII века (`unit.script:1062-1080`): содержание 60 золота
/// (`objprop.consume[gc_resource_type_gold] := 60`, `:1071`), `bturnoff`
/// (`:1069`). Признака `bnohungry` у него НЕТ — базовые 30 еды он платит
/// наравне со всеми.
fn officer_class() -> UnitClass {
    let mut c = class("officer", [0, 0, 0, 60, 0, 0], false, false, 100);
    c.bturnoff = true;
    c
}

/// Барабанщик XVII века (`unit.script:1114-1130`): содержания нет вовсе,
/// `bturnoff` (`:1119`), `bnohungry` тоже нет.
fn drummer_class() -> UnitClass {
    let mut c = class("drummer", [0; NUM_RESOURCES], false, false, 100);
    c.bturnoff = true;
    c
}

/// Шахта, добывающая ЕДУ: нужна ровно затем, чтобы у игрока был `resincome` —
/// доход и расход считаются разными знаменателями (25 000 против 2 000 000,
/// player.script:251, 282), и порядок их применения в тике наблюдаем.
fn food_mine() -> BuildingClass {
    let mut c = BuildingClass::simple("foodmine", 2500, Footprint::rect(2, 2));
    c.usage = USAGE_MINE;
    c.peasant_absorber = 5;
    c.produce[RES_FOOD as usize] = 13;
    c.clearance = 0;
    c
}

/// Мир ОБЪЯВЛЕННОЙ партии на двух слотах, сложность и опция голода настраиваются.
fn match_world(difficulty: i8, famine: bool) -> World {
    let mut w = World::new(7, Map::open(200, 200), classes()).with_building_classes(vec![
        food_mine(),
        BuildingClass::simple("house", 1000, Footprint::rect(2, 2)),
    ]);
    w.set_difficulty(difficulty);
    w.set_famine_option(famine);
    w.start_match(&[0, 1]);
    w
}

fn army(w: &mut World, owner: u8, class: u16, n: u32) {
    for i in 0..n {
        let p = V2::new(Fx::from_num(10 + (i % 40)), Fx::from_num(10 + i / 40));
        w.spawn(owner, class, p);
    }
}

fn steps(w: &mut World, n: u64) {
    for _ in 0..n {
        w.step(&[]);
    }
}

fn alive(w: &World, owner: u8) -> usize {
    w.alive_by_owner(owner)
}

// ---- Половина А: казна ----------------------------------------------------

/// §10.1: 10 «крестьян» (`consume[food] = 10·62 = 620`), еда 1000, 1000 тиков
/// без дохода — потрачено ровно 49 еды (620·160·1000 / 2 000 000 = 49).
#[test]
fn consume_rate_matches_original() {
    let mut w = match_world(1, false);
    army(&mut w, 0, PEASANT, 10);
    w.set_resources(0, [1000, 0, 0, 0, 0, 0]);
    steps(&mut w, 1000);
    assert_eq!(w.resources(0)[RES_FOOD as usize], 951, "1000 − 49");
}

/// §10.2: один мушкетёр (`consume[food] = 30`), еда 0 — флаг голода остаётся
/// false до тика 416 включительно и встаёт true на тике 417
/// (2 000 000 / (160·30) = 416.67).
#[test]
fn famine_flag_delay() {
    let mut w = match_world(1, false);
    army(&mut w, 0, EATER, 1);
    w.set_resources(0, [0; NUM_RESOURCES]);
    steps(&mut w, 416);
    assert!(!w.player(0).famine(), "на 416 тике флаг ещё не взведён");
    steps(&mut w, 1);
    assert!(w.player(0).famine(), "на 417 тике флаг встал");
}

/// §10.3: гашение флагов асимметрично. Голод снимается при `food > 0`,
/// бунт — только при `gold >= 2` (player.script:318, 320).
#[test]
fn flag_clear_thresholds_are_asymmetric() {
    // Сложность `none`: флаги взводятся половиной А, но никто не бунтует и не
    // мрёт. Расход золота МЕДЛЕННЫЙ (4/тик), поэтому на тике проверки value=0
    // и порог гашения решает ХВОСТ (player.script:318-321), а не списание.
    let mut w = match_world(-1, false);
    army(&mut w, 0, EATER, 1); // ест еду (30/тик)
    army(&mut w, 0, GOLDSLOW, 1); // ест золото (4/тик)
    w.set_resources(0, [0; NUM_RESOURCES]);
    // Довести оба флага до взведения (еда ~417 тик, золото ~3125 тик).
    steps(&mut w, 3200);
    assert!(w.player(0).famine(), "еда кончилась");
    assert!(
        w.player(0).rebellion(),
        "золото кончилось при нулевом доходе"
    );

    // Одна еда гасит голод (порог food > 0) — но не мгновенно: приход лежит в
    // накопителе `setres` и становится тратимым на ближайшем `WriteRes`, то
    // есть через ≤ 2 тика (`writeres.inc:87-91`, `sim::treasury`), а списание
    // читает тратимую казну.
    w.add_resource(0, RES_FOOD, 1);
    steps(&mut w, 2);
    assert!(!w.player(0).famine(), "1 еды достаточно");

    // Одна монета золота бунт НЕ гасит (порог gold >= 2).
    w.add_resource(0, RES_GOLD, 1);
    steps(&mut w, 2);
    assert!(w.player(0).rebellion(), "1 золота бунт не снимает");
    // Две — гасят.
    w.add_resource(0, RES_GOLD, 1);
    steps(&mut w, 2);
    assert!(!w.player(0).rebellion(), "2 золота снимают бунт");
}

/// §10.4: игрок из одних наёмников (bnohungry) — `consume[food] = 0`, флаг
/// голода не встаёт никогда даже при нулевой еде, и никто не умирает.
#[test]
fn nohungry_army_never_starves() {
    let mut w = match_world(2, true);
    army(&mut w, 0, MERC, 20);
    w.set_resources(0, [0, 0, 0, 100_000, 0, 0]); // золота вдоволь
    steps(&mut w, 500);
    assert!(!w.player(0).famine(), "наёмники еды не едят");
    assert_eq!(alive(&w, 0), 20, "никто не умер от голода");
}

// ---- Половина Б: броски ---------------------------------------------------

/// §10.7: сложность `none` (-1) — юниты бессмертны от голода (0 бросков).
#[test]
fn difficulty_none_never_kills() {
    let mut w = match_world(-1, true);
    army(&mut w, 0, EATER, 200);
    w.set_resources(0, [0; NUM_RESOURCES]);
    steps(&mut w, 1000);
    assert!(w.player(0).famine(), "флаг взведён");
    assert_eq!(alive(&w, 0), 200, "при difficulty=-1 никто не умирает");
}

/// §10.4/§8: голод при выключенной опции матча (`famine = false`) НЕ убивает,
/// хотя флаг взводится и содержание списывается.
#[test]
fn famine_option_off_keeps_units_alive() {
    let mut w = match_world(2, false);
    army(&mut w, 0, EATER, 200);
    w.set_resources(0, [0; NUM_RESOURCES]);
    steps(&mut w, 1000);
    assert!(w.player(0).famine(), "флаг всё равно взведён (половина А)");
    assert_eq!(alive(&w, 0), 200, "без опции голода смертей нет");
}

/// §10.5: голод убивает по броску, детерминированно. Обычный юнит (100 мс)
/// тает быстрее крестьянина (135 мс): за одинаковое число тиков у него больше
/// бросков. Числа — точные по фиксированному сиду.
#[test]
fn famine_kills_deterministically_and_cadence_matters() {
    // Обычные юниты (100 мс).
    let mut wa = match_world(2, true);
    army(&mut wa, 0, EATER, 1000);
    wa.set_resources(0, [0; NUM_RESOURCES]);
    steps(&mut wa, 200);
    let dead_fast = 1000 - alive(&wa, 0);

    // Крестьяне (135 мс) — тот же прогон, меньше бросков → меньше смертей.
    let mut wb = match_world(2, true);
    army(&mut wb, 0, PEASANT, 1000);
    wb.set_resources(0, [0; NUM_RESOURCES]);
    steps(&mut wb, 200);
    let dead_slow = 1000 - alive(&wb, 0);

    // Детерминизм: полоса вокруг ожидания (≈142 против ≈107, спека §10.5).
    assert!(
        (100..=190).contains(&dead_fast),
        "обычные юниты: погибло {dead_fast}"
    );
    assert!(
        (70..=150).contains(&dead_slow),
        "крестьяне: погибло {dead_slow}"
    );
    assert!(
        dead_fast > dead_slow,
        "100 мс тает быстрее 135 мс: {dead_fast} против {dead_slow}"
    );
    // Повтор даёт то же число — поток ГПСЧ детерминирован.
    let mut wc = match_world(2, true);
    army(&mut wc, 0, EATER, 1000);
    wc.set_resources(0, [0; NUM_RESOURCES]);
    steps(&mut wc, 200);
    assert_eq!(1000 - alive(&wc, 0), dead_fast, "повтор даёт то же число");
}

/// §10.8: бунт ПЕРЕНОСИТ наёмника к слоту 11, а не убивает. Юнит жив, сменил
/// владельца, очки старого хозяина упали.
#[test]
fn rebellion_moves_mercenary_to_slot_eleven() {
    let mut w = match_world(2, true); // порог бунта 6000/32768 — быстро
    army(&mut w, 0, MERC, 50);
    // Золота нет, дохода нет ⇒ brebellion (resconsume[gold] > 0 = resincome).
    w.set_resources(0, [0; NUM_RESOURCES]);
    let score_before = w.scores(0);
    assert!(score_before > 0, "50 наёмников дали очки при рождении");
    // Флаг встаёт около тика 31 (золото 400·160·31 ≈ 2e6); проверяем раньше,
    // чем все наёмники разбегутся и обнулят consume[gold] (иначе хвост
    // `consume[gold] <= 0` погасит флаг).
    steps(&mut w, 33);
    assert!(w.player(0).rebellion(), "бунт взведён");
    // Доигрываем: часть наёмников уходит к слоту 11 (MERCENARY = 11), живыми.
    steps(&mut w, 40);
    let with_owner0 = w.alive_by_owner(0);
    let with_owner11 = w.alive_by_owner(11);
    assert!(with_owner11 > 0, "кто-то перешёл к слоту 11");
    assert_eq!(with_owner0 + with_owner11, 50, "все живы, никто не убит");
    assert!(
        w.scores(0) < score_before,
        "очки старого хозяина упали (−score·3 за наёмника)"
    );
    // Бунт — единственный переход владельца МИМО `stats::unit_removed`
    // (там `unit_rebelled`), поэтому производные счётчики проверяются прямо
    // здесь (кирпич N-P5, конвенция `perf-plan.md` §6.4).
    w.check_derived_caches()
        .expect("счётчики живых после бунта разошлись с пересчётом");
}

/// Наёмник, УЖЕ принадлежащий слоту 11, не бунтует снова (plInd <> 11), и слоту
/// 11 содержание не списывается (progress.inc:144).
#[test]
fn slot_eleven_pays_no_upkeep_and_does_not_rebel() {
    let mut w = match_world(2, true);
    // Спавним наёмника прямо на слот 11.
    army(&mut w, 11, MERC, 10);
    w.set_resources(11, [0; NUM_RESOURCES]);
    steps(&mut w, 200);
    assert!(!w.player(11).rebellion(), "слоту 11 расход не считается");
    assert_eq!(w.alive_by_owner(11), 10, "наёмники слота 11 на месте");
}

/// Сложность СЛОТОВАЯ (задача П23, `gPlayer[i].difficulty`,
/// initmapgen.inc:131-133): в ОДНОМ мире два слота с разными уровнями мрут с
/// разной частотой, потому что порог голодной смерти берётся у владельца
/// юнита, а не у партии (50 из 32768 при `hard`+, 12 при `normal`,
/// nothing.inc:482).
///
/// Мир поднимается сквозным путём — `start::deploy` с `bots`, — поэтому тест
/// заодно доказывает, что выбранный в лобби уровень доезжает до порогов, а не
/// оседает флагом. Точек в расстановке нет: `deploy` объявляет партию,
/// расставляет боты и выходит, армии сеет тест.
#[test]
fn slot_difficulty_changes_the_famine_rate() {
    let mut w = World::new(7, Map::open(200, 200), classes());
    w.set_difficulty(1); // человек — `normal`, порог 12
    w.set_famine_option(true);
    sim::start::deploy(
        &mut w,
        7,
        &sim::MatchStart {
            points: Vec::new(),
            slots: vec![0, 1],
            // Слот 1 — бот «Невозможный» (4): порог 50, вчетверо чаще.
            bots: vec![None, Some(4)],
            colors: Vec::new(),
            // Раздача точек: команд нет, «Союзники: как есть».
            teams: Vec::new(),
            spawn_allies: sim::start::SPAWN_ALLIES_AS_IS,
            setting: 0,
            set: None,
            century18: sim::start::Century18::Default,
            sandbox: false,
        },
    );
    assert_eq!(w.player(0).difficulty(), 1);
    assert_eq!(w.player(1).difficulty(), 4);

    army(&mut w, 0, EATER, 1000);
    army(&mut w, 1, EATER, 1000);
    w.set_resources(0, [0; NUM_RESOURCES]);
    w.set_resources(1, [0; NUM_RESOURCES]);
    steps(&mut w, 200);

    let (dead_human, dead_bot) = (1000 - alive(&w, 0), 1000 - alive(&w, 1));
    assert!(dead_human > 0 && dead_bot > 0, "голодают обе стороны");
    // Пороги 50 против 12 — примерно вчетверо; берём с большим запасом на
    // выбывание (умерший больше не бросает) и на конечность выборки.
    assert!(
        dead_bot > dead_human * 2,
        "у слота с difficulty=4 должно умереть заметно больше: \
         человек {dead_human}, бот {dead_bot}"
    );
    // И это НЕ различие сторон само по себе: при равных уровнях разрыв уходит.
    let mut same = World::new(7, Map::open(200, 200), classes());
    same.set_difficulty(1);
    same.set_famine_option(true);
    same.start_match(&[0, 1]);
    army(&mut same, 0, EATER, 1000);
    army(&mut same, 1, EATER, 1000);
    same.set_resources(0, [0; NUM_RESOURCES]);
    same.set_resources(1, [0; NUM_RESOURCES]);
    steps(&mut same, 200);
    let (a, b) = (1000 - alive(&same, 0), 1000 - alive(&same, 1));
    assert!(
        b < a * 2 && a < b * 2,
        "при одинаковой сложности стороны тают одинаково: {a} и {b}"
    );
}

// ---- §10.6, §10.7: каданс и число обращений к ГПСЧ -------------------------

/// Сколько раз мир дёрнул `World::rng` за `n` тиков.
///
/// Считается сверкой состояния: `Rng` — часть мира и сравним по значению
/// (`PartialEq`), поэтому копия «до» прокручивается вперёд, пока не совпадёт с
/// состоянием «после». Ограничитель ловит расхождение реализации, а не
/// подбирает ответ.
fn rng_draws(w: &mut World, n: u64) -> u32 {
    let before = w.rng.clone();
    steps(w, n);
    let after = w.rng.clone();
    let mut probe = before;
    for k in 0..100_000u32 {
        if probe == after {
            return k;
        }
        probe.next_u64();
    }
    panic!("поток ГПСЧ ушёл больше чем на 100000 обращений");
}

/// §10.6 и §10.7: каданс стейт-машины — ровно один бросок на переполнение,
/// ровно одно обращение к ГПСЧ на бросок (`nothing.inc:482`, единственная
/// ветка по решению владельца — `improvements.ron/famine-single-rng-roll`).
///
/// | класс | интервал | окно | бросков |
/// |---|---:|---:|---:|
/// | обычный юнит | 100 мс | 2 тика | 1 |
/// | крестьянин | 135 мс | 27 тиков | 10 |
/// | `battleship` (бунт) | 60 мс | 6 тиков | 5 |
///
/// Фаза накопителя у первого заспавненного юнита нулевая
/// (`(index·37) mod interval` при `index = 0`), поэтому окна ловят ровно
/// целое число переполнений.
#[test]
fn rng_draws_match_the_state_machine_cadence() {
    // difficulty = 0: порог 5 из 32768 — за десяток бросков юнит почти
    // наверняка жив, и число обращений не съедает выбывание.
    let famine_draws = |class: u16, window: u64| {
        let mut w = match_world(0, true);
        army(&mut w, 0, class, 1);
        w.set_resources(0, [0; NUM_RESOURCES]);
        // Дать флагу встать (одному едоку нужно 417 тиков при 30 еды,
        // крестьянину 62 — 202); ГПСЧ до этого молчит.
        while !w.player(0).famine() {
            w.step(&[]);
        }
        // Выровнять фазу накопителя: считаем с начала интервала.
        let interval = u64::from(w.classes[class as usize].sm_interval_ms);
        while w.units[0].sm_acc != 0 {
            w.step(&[]);
        }
        assert_eq!(alive(&w, 0), 1, "юнит обязан дожить до замера");
        (rng_draws(&mut w, window), interval)
    };
    assert_eq!(famine_draws(EATER, 2).0, 1, "100 мс: 1 бросок за 2 тика");
    assert_eq!(famine_draws(PEASANT, 27).0, 10, "135 мс: 10 бросков за 27");

    // Голод при выключенной опции матча ГПСЧ не трогает вовсе — это же
    // доказывает, что в окне нет посторонних источников случайности.
    let mut quiet = match_world(0, false);
    army(&mut quiet, 0, EATER, 1);
    quiet.set_resources(0, [0; NUM_RESOURCES]);
    while !quiet.player(0).famine() {
        quiet.step(&[]);
    }
    assert_eq!(rng_draws(&mut quiet, 100), 0, "без бросков поток стоит");

    // Бунт корабельного наёмника: 60 мс = 5 бросков за 6 тиков.
    let mut ship = match_world(0, false); // опция голода бунта не касается
    army(&mut ship, 0, SHIPMERC, 1);
    ship.set_resources(0, [0; NUM_RESOURCES]);
    while !ship.player(0).rebellion() {
        ship.step(&[]);
    }
    while ship.units[0].sm_acc != 0 {
        ship.step(&[]);
    }
    assert_eq!(rng_draws(&mut ship, 6), 5, "60 мс: 5 бросков за 6 тиков");
}

/// §10.7 и §5.4: при `difficulty = -1` (`gc_player_difficulty_none`,
/// dmscript.global:781) бросков НЕ ПРОИСХОДИТ вовсе — не «бросок с нулевым
/// порогом». Для lockstep важно именно число обращений.
#[test]
fn difficulty_none_draws_nothing_at_all() {
    let mut w = match_world(-1, true);
    army(&mut w, 0, EATER, 50);
    w.set_resources(0, [0; NUM_RESOURCES]);
    while !w.player(0).famine() {
        w.step(&[]);
    }
    assert_eq!(rng_draws(&mut w, 200), 0);
    assert_eq!(alive(&w, 0), 50);
}

// ---- §5.1: гейт `bplayable` ------------------------------------------------

/// Юнит, СИДЯЩИЙ В ШАХТЕ, ест (счётчик набирается по факту существования,
/// unit.script:3809-3821), но не голодает и не дезертирует: до блоков
/// `nothing.inc:450` и `:487` доходит только `bplayable`-объект
/// (`GetGameObjectMyPlayableObject`, nothing.inc:126).
#[test]
fn a_unit_hidden_in_a_mine_eats_but_never_starves() {
    // Порог голодной смерти 50 из 32768 — самый частый (nothing.inc:482).
    let mut w = match_world(4, true);
    // Дом (класс 1), а не шахта: сидящие внутри не должны ещё и приносить
    // доход, иначе замер расхода поедет.
    let mine = w
        .place_building_forced(0, 1, V2::from_int(60, 60))
        .expect("дом");
    let hidden: Vec<_> = (0..20)
        .map(|_| {
            let u = w.spawn(0, EATER, V2::from_int(60, 66));
            w.units[u.index as usize].inside = Some(mine);
            w.buildings[mine.index as usize].inside.push(u);
            u
        })
        .collect();
    w.set_resources(0, [1000, 0, 0, 0, 0, 0]);
    steps(&mut w, 1000);
    // Ели всё это время: 20 · 30 = 600 еды расхода, 600·160·1000/2e6 = 48.
    assert_eq!(
        w.resources(0)[RES_FOOD as usize],
        1000 - 48,
        "спрятанные едят"
    );
    // Флаг голода на них не действует.
    w.set_resources(0, [0; NUM_RESOURCES]);
    steps(&mut w, 1000);
    assert!(w.player(0).famine(), "флаг взведён");
    assert!(
        hidden.iter().all(|u| w.unit(*u).is_some()),
        "ни один спрятанный не умер от голода"
    );
}

// ---- §10.9: порядок в тике -------------------------------------------------

/// §10.9а: доход применяется РАНЬШЕ расхода в том же тике
/// (`progress.inc:146-147` зовёт `_player_ProcessResourceIncome`, затем
/// `_player_ProcessResourceConsume`), поэтому игрок, чей доход ровно
/// покрывает содержание, голода не ловит НИКОГДА даже при нулевом запасе.
///
/// Знаменатели у дохода и расхода разные — 25 000 против 2 000 000
/// (player.script:251, 282), — поэтому «ровно покрывает» здесь означает
/// `resincome · 80 = resconsume`: шахта с `produce[food] = 13` против
/// расхода 1040 (980 своих у едока + 30 базы едока + 30 базы крестьянина в
/// шахте). Оба накопителя переполняются на одних и тех же тиках, и еда весь
/// прогон стоит на нуле: пришло 1 — тут же ушло 1.
#[test]
fn income_covering_consume_never_lets_famine_in() {
    let mut w = match_world(4, true);
    let mine = w
        .place_building_forced(0, 0, V2::from_int(60, 60))
        .expect("шахта");
    assert!(w.buildings[mine.index as usize].built);
    // Работник внутри шахты — источник дохода (`mine::income` считает
    // сидящих). Сажаем напрямую: дорога до шахты сожгла бы первые тики без
    // дохода, и баланс был бы уже не «ровно».
    let p = w.spawn(0, EATER, V2::from_int(60, 66));
    w.units[p.index as usize].inside = Some(mine);
    w.buildings[mine.index as usize].inside.push(p);
    army(&mut w, 0, BIGEATER, 1);
    w.set_resources(0, [0; NUM_RESOURCES]);

    // Расход: 980 своих у едока + 30 базы едока + 30 базы работника = 1040.
    let consume = sim::upkeep::consume(&w, 0)[RES_FOOD as usize];
    let income = sim::mine::income(&w, 0)[RES_FOOD as usize];
    assert_eq!(
        consume,
        income * 80,
        "доход ровно покрывает расход: {income} · 80 против {consume}"
    );

    // Казна двойная: доход тика ложится в накопитель `setres`, а тратимым
    // становится на ближайшем `WriteRes` — через ≤ 2 тика
    // (`writeres.inc:87-91`, `sim::treasury`). Даём буфер в пять единиц еды,
    // иначе первое списание увидит пустую казну не потому, что дохода нет, а
    // потому, что он ещё в накопителе. Буфера хватает на единицы тиков:
    // пропади доход — голод всё равно взведётся задолго до конца прогона.
    w.set_resources(0, [5, 0, 0, 0, 0, 0]);

    for _ in 0..1000 {
        w.step(&[]);
        assert!(
            !w.player(0).famine(),
            "тик {}: доход обязан успеть раньше расхода",
            w.tick
        );
    }
    assert_eq!(alive(&w, 0), 2, "никто не умер");
}

/// §10.9б: курс рынка (`_res_CalcDeltaResources`, res.script:252-268) читает
/// суммы казны ПОСЛЕ списания содержания — значит `upkeep::run` в тике стоит
/// раньше `market::run`. Снимок `garr_res_trg` обязан совпасть с казной
/// после расхода, а не до.
#[test]
fn market_snapshot_is_taken_after_the_upkeep_is_paid() {
    let mut w = match_world(1, false);
    army(&mut w, 0, PEASANT, 10); // 620 еды расхода
    w.set_resources(0, [1000, 0, 0, 0, 0, 0]);
    // Тик 21 — первый, на котором накопитель переполняется (§10.1).
    steps(&mut w, 21);
    let food: i64 = (0..12).map(|p| w.resources(p)[RES_FOOD as usize]).sum();
    assert_eq!(
        w.resources(0)[RES_FOOD as usize],
        999,
        "первая единица ушла"
    );
    assert_eq!(
        w.economy().total(RES_FOOD),
        food,
        "курс увидел казну уже без списанной единицы"
    );
}

/// §10.9в и §8: голод, доевший армию, — это поражение. Последний юнит умирает
/// от броска, `farmused` падает до нуля, ближайшая проверка живости
/// (`progress.inc:89-135`) ставит `lose`.
#[test]
fn famine_that_eats_the_last_unit_loses_the_match() {
    let mut w = match_world(4, true); // порог 50 из 32768
    army(&mut w, 0, EATER, 3);
    army(&mut w, 1, EATER, 3); // противник с едой — матч не кончается ничьей
    w.set_resources(0, [0; NUM_RESOURCES]);
    w.set_resources(1, [1_000_000, 0, 0, 0, 0, 0]);
    // Ждём, пока голод доест слот 0, и ещё немного — на проверку живости
    // (раз в 8 с = 160 тиков) и на `_misc_CheckEndGame`.
    for _ in 0..20_000 {
        w.step(&[]);
        if w.victory(0) == Victory::Lose {
            break;
        }
    }
    assert_eq!(alive(&w, 0), 0, "голод доел армию");
    assert_eq!(w.victory(0), Victory::Lose);
}

// ---- §10.10: камень и дерево беззубы ---------------------------------------

/// §6 и §10.10: нехватка камня и дерева НЕ даёт последствий — в `case`
/// оригинала (player.script:294-311) есть только еда и золото. Остаток
/// списывается, флагов нет, юниты живы.
#[test]
fn stone_and_wood_have_no_teeth() {
    let mut w = match_world(4, true);
    army(&mut w, 0, STONEEATER, 10); // 5000 камня и 5000 дерева расхода
    w.set_resources(0, [1_000_000, 3, 3, 0, 0, 0]);
    steps(&mut w, 1000);
    // 5000·160·1000 / 2e6 = 400 запрошено, было 3 — забрали остаток и всё.
    assert_eq!(w.resources(0)[RES_STONE as usize], 0);
    assert_eq!(w.resources(0)[RES_WOOD as usize], 0);
    assert!(!w.player(0).famine(), "еда есть — голода нет");
    assert!(!w.player(0).rebellion(), "золото не тратится — бунта нет");
    assert_eq!(alive(&w, 0), 10, "никто не умер от нехватки камня");
}

/// §10.1 (хвост): первая единица еды уходит на тике 21, а не на первом.
/// `20 · 160 · 620 = 1 984 000 < 2 000 000 <= 21 · 99 200`.
#[test]
fn the_first_unit_of_food_leaves_on_tick_twenty_one() {
    let mut w = match_world(1, false);
    army(&mut w, 0, PEASANT, 10);
    w.set_resources(0, [1000, 0, 0, 0, 0, 0]);
    steps(&mut w, 20);
    assert_eq!(w.resources(0)[RES_FOOD as usize], 1000, "20 тиков — ничего");
    steps(&mut w, 1);
    assert_eq!(w.resources(0)[RES_FOOD as usize], 999);
}

/// §5.3 шаг 3: ушедший наёмник ВЫХОДИТ ИЗ ОТРЯДА бывшего хозяина.
///
/// `_misc_ChangePlayer:914` зовёт `_unit_RemoveObjFromPlayerCounters`, а тот
/// снимает юнита с `TSquad` и распускает опустевший отряд
/// (unit.script:3909-3925) — ровно как при захвате. Иначе дезертир остался бы
/// в строю прежнего владельца и держал бы за собой клетку маски.
///
/// Наёмного строя в m1-наборе нет, поэтому наёмником объявлен пикинёр: строй
/// собирается штатной командой, а признак `bmercenary` (unit.script:613-614)
/// — свойство класса, от способа сборки отряда не зависящее.
#[test]
fn a_rebel_leaves_the_squad_of_his_old_owner() {
    use sim::scenario::{CLASS_DRUMMER, CLASS_OFFICER, CLASS_PIKEMAN};
    let mut classes = sim::scenario::m1_classes();
    classes[CLASS_PIKEMAN as usize].mercenary = true;
    // Содержание в золоте, как у наёмной пехоты (unit.script:729): флаг бунта
    // встаёт за считанные десятки тиков.
    classes[CLASS_PIKEMAN as usize].consume[RES_GOLD as usize] = 400;
    // `usage` крестьянина — чтобы игрок без ратуши считался живым
    // (progress.inc:89-123) и фаза добивания не снесла отряд раньше бунта.
    // На сборку строя usage не влияет: маска подбирается по sid
    // (country.script:2512-2566).
    classes[CLASS_PIKEMAN as usize].usage = sim::class::USAGE_PEASANT;
    let mut w = World::new(3, Map::open(96, 96), classes);
    w.set_difficulty(4); // порог ухода 6000 из 32768 (nothing.inc:492)
    w.set_famine_option(false); // проверяем бунт, не голод
    w.start_match(&[0, 1]);

    let soldiers: Vec<_> = (0..15)
        .map(|k| {
            let (col, row) = (k % 8, k / 8);
            w.spawn(0, CLASS_PIKEMAN, Map::tile_center(30 + col, 30 + row))
        })
        .collect();
    let officer = w.spawn(0, CLASS_OFFICER, Map::tile_center(28, 30));
    let drummer = w.spawn(0, CLASS_DRUMMER, Map::tile_center(28, 32));
    w.set_resources(0, [1_000_000, 0, 0, 1_000_000, 0, 0]);
    w.step(&[sim::Command::FormSquad {
        officer,
        drummer,
        soldiers: soldiers.clone(),
        kind: sim::formation::FormationKind::Line,
    }]);
    steps(&mut w, 200);
    assert!(w.squads[0].alive, "отряд собрался");
    // 15 рядовых плюс офицер с барабанщиком — они тоже члены отряда.
    assert_eq!(w.squads[0].members(&w).count(), 17);

    // Золото кончилось — пошёл бунт.
    w.set_resources(0, [1_000_000, 0, 0, 0, 0, 0]);
    for _ in 0..2000 {
        w.step(&[]);
        if w.alive_by_owner(11) > 0 {
            break;
        }
    }
    let gone = w.alive_by_owner(11);
    assert!(gone > 0, "хоть один наёмник ушёл к слоту 11");
    // Ни один дезертир не остался в отряде бывшего хозяина.
    for id in w.squads[0].members(&w) {
        assert_eq!(w.unit(id).unwrap().owner, 0, "в строю только свои");
    }
    assert!(
        w.units
            .iter()
            .filter(|u| u.alive && u.owner == 11)
            .all(|u| u.squad.is_none()),
        "у дезертира нет отряда"
    );
}

/// Опция голода едет в реплее и разворачивается в мир (как лимит населения).
#[test]
fn famine_and_difficulty_ride_the_replay() {
    let mut r = sim::scenario::sandbox(1, 7);
    r.famine = true;
    r.difficulty = 3;
    r.peacetime = 11;
    let w = r.world();
    assert!(w.famine_option());
    assert_eq!(w.difficulty(), 3);
    assert_eq!(w.peacetime_option(), 11);
    assert_eq!(w.peacetime_ticks(), 18_000, "15 минут");
}

// ---- «приоритет офицера и барабанщика» при голоде: его в оригинале НЕТ ----

/// Баг владельца 8 («в оригинале барабанщик и офицер имеют приоритет при
/// добыче») в части голода ОПРОВЕРГНУТ оригиналом — и опровержение закреплено
/// числом, чтобы «приоритет» не завели потом на слух.
///
/// Бросок смерти (`nothing.inc:449-486`) гейтится ровно двумя признаками
/// класса: `bbuilding` и `bnohungry`. Ни офицер (`unit.script:1062-1113`), ни
/// барабанщик (`:1114-1140`) `bnohungry` не несут — его в скрипте ставят
/// только наёмникам (`:1055-1057`). Порог 50 из 32768 при `hard`+
/// (`nothing.inc:482`) от вида юнита не зависит вовсе, а каданс стейт-машины
/// у обоих 100 мс — как у рядовой пехоты (у крестьянина был бы 135, и число
/// смертей упало бы, см. `famine_kills_deterministically_and_cadence_matters`).
///
/// Отсюда проверяемое число: три прогона по 1000 юнитов от одного зерна дают
/// ОДИНАКОВОЕ число смертей — поток ГПСЧ и пороги совпадают до броска. На
/// `REPLAY_VERSION` 83 это 150 из 1000 за 200 тиков; полоса вокруг ожидания
/// та же, что у соседнего теста кадансов, потому что зерно общее.
#[test]
fn officer_and_drummer_starve_like_the_rank_and_file() {
    fn dead(class_id: u16) -> usize {
        let mut w = match_world(2, true);
        army(&mut w, 0, class_id, 1000);
        w.set_resources(0, [0; NUM_RESOURCES]);
        steps(&mut w, 200);
        1000 - alive(&w, 0)
    }
    let rank = dead(EATER);
    assert!((100..=190).contains(&rank), "рядовые: погибло {rank}");
    assert_eq!(
        dead(OFFICER),
        rank,
        "офицер голодает ровно как рядовой: льготы в nothing.inc:454 нет"
    );
    assert_eq!(
        dead(DRUMMER),
        rank,
        "барабанщик голодает ровно как рядовой: льготы в nothing.inc:454 нет"
    );
}

/// Второе следствие того же разбора: содержание офицера — не льгота, а
/// НАЦЕНКА. Каждый рот берёт базовые 30 еды (`gc_obj_foodperunit`,
/// dmscript.global:808, гейт `bnohungry` — unit.script:3820-3821), и офицер
/// вдобавок 60 золота (`unit.script:1071`), барабанщик — ничего
/// (`:1114-1130`). Никакого «первым получить из казны» в
/// `_player_ProcessResourceConsume` (player.script:270-322) нет: списание
/// идёт одной суммой по игроку, а не по юнитам в каком-либо порядке.
#[test]
fn officer_pays_gold_on_top_of_the_same_thirty_of_food() {
    let mut w = match_world(2, true);
    army(&mut w, 0, OFFICER, 10);
    army(&mut w, 0, DRUMMER, 10);
    let c = sim::upkeep::consume(&w, 0);
    assert_eq!(
        c[RES_FOOD as usize],
        20 * sim::upkeep::FOOD_PER_UNIT,
        "20 ртов по 30 еды: ни офицеру, ни барабанщику скидки нет"
    );
    assert_eq!(
        c[RES_GOLD as usize],
        10 * 60,
        "золото берут только 10 офицеров по 60 (unit.script:1071)"
    );
}

/// Кирпич N-P8: `resconsume` игрока — производный СЧЁТЧИК, как у оригинала
/// (`+=` в `_unit_AddObjToPlayerCounters`, unit.script:3810 и :3821; `-=` в
/// `_unit_RemoveObjFromPlayerCounters`, :3896 и :3907), а не проход по юнитам
/// на каждый вопрос.
///
/// Тест пиннит «счётчик == пересчёт» на всех трёх переходах владельца:
/// рождение, смерть и бунт наёмника (единственный переход мимо первых двух).
/// Пересчёт берётся не у [`sim::upkeep::consume`] — он сам читает счётчик, —
/// а у `World::check_derived_caches`, который сверяет кэш с честным проходом,
/// плюс у арифметики по бумажке.
#[test]
fn consume_counter_matches_the_full_pass_on_every_owner_change() {
    let mut w = match_world(2, false);
    army(&mut w, 0, EATER, 5);
    army(&mut w, 0, OFFICER, 3);
    army(&mut w, 0, MERC, 4);
    army(&mut w, 1, EATER, 2);
    w.ensure_counts_for_test();
    w.check_derived_caches().expect("после рождения");

    let food = RES_FOOD as usize;
    let gold = RES_GOLD as usize;
    // 8 ртов по 30 (наёмник — `bnohungry`), 3 офицера по 60 золота,
    // 4 наёмника по 400.
    assert_eq!(sim::upkeep::consume(&w, 0)[food], 8 * 30);
    assert_eq!(sim::upkeep::consume(&w, 0)[gold], 3 * 60 + 4 * 400);
    assert_eq!(sim::upkeep::consume(&w, 1)[food], 2 * 30);

    // Смерть: `-=` по обоим слагаемым.
    w.kill(sim::world::UnitId {
        index: 0,
        generation: 0,
    });
    w.check_derived_caches().expect("после смерти");
    assert_eq!(sim::upkeep::consume(&w, 0)[food], 7 * 30);

    // Бунт: расход переезжает к слоту 11 целиком.
    w.set_resources(0, [0; NUM_RESOURCES]);
    let before_eleven = sim::upkeep::consume(&w, sim::player::MERCENARY)[gold];
    steps(&mut w, 400);
    w.check_derived_caches().expect("после бунта");
    let after_eleven = sim::upkeep::consume(&w, sim::player::MERCENARY)[gold];
    assert!(
        after_eleven > before_eleven,
        "дезертиры должны утащить своё содержание к слоту 11: было {before_eleven}, стало {after_eleven}"
    );
    assert_eq!(
        sim::upkeep::consume(&w, 0)[gold] + after_eleven,
        3 * 60 + 4 * 400,
        "сумма по игрокам сохраняется: бунт переносит, а не создаёт расход"
    );
}
