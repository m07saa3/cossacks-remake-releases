//! Тесты сетки апгрейдов и найма: клетки из `UpgradeDef`, кнопка посева поля,
//! варианты наций и те же проверки на ЖИВЫХ данных игры.

use super::*;

use sim::building::{BuildingClass, Footprint};
use sim::upgrade::UpgradeOrder;
use sim::{Map, UpgradeDef};

/// Запись апгрейда для стенда: `place` — префикс sid, как в ядре
/// (country.script:661-667).
pub(super) fn def(cid: u8, sid: &str, level: i32, x: u8, y: u8) -> UpgradeDef {
    UpgradeDef {
        cid,
        sid: sid.to_string(),
        place: sid.split('.').next().unwrap_or(sid).to_string(),
        level,
        itype: sim::nation::upg_type::EFFECTFOOD,
        value: 10,
        enabled: true,
        time_frames: 320,
        x,
        y,
        price: [0; sim::class::NUM_RESOURCES],
        individual: false,
        requirements: Vec::new(),
        links: Vec::new(),
    }
}

/// Мир с двумя классами зданий (`aca` стоит, `bla` — нет) и таблицей
/// апгрейдов; возвращает выделенную академию.
pub(super) fn stand(defs: Vec<UpgradeDef>) -> (sim::World, BuildingId) {
    let aca = BuildingClass::simple("ausaca", 1000, Footprint::rect(3, 3));
    let bla = BuildingClass::simple("ausbla", 1000, Footprint::rect(3, 3));
    let mut w = sim::World::new(1, Map::open(64, 64), Vec::new())
        .with_building_classes(vec![aca, bla])
        .with_upgrades(defs);
    w.set_nation(0, 0);
    w.set_resources(0, [100_000; sim::class::NUM_RESOURCES]);
    let id = w
        .place_building(0, 0, Map::tile_center(10, 10))
        .expect("академия поставлена");
    (w, id)
}

fn index_of(w: &sim::World, sid: &str) -> u16 {
    sim::upgrade::def_index(&w.upgrade_defs, 0, sid).expect("апгрейд есть в таблице")
}

fn slots_of(w: &sim::World, id: BuildingId) -> Vec<Slot> {
    upgrade_slots(w, 0, id, &[id], &HudAtlasRes::default())
}

/// Клетки и бейджи берутся из записи апгрейда (`:1908`, `:1916-1917`);
/// чужая нация и чужая панель в сетку не попадают (`:1826-1829`).
#[test]
fn upgrade_grid_takes_cells_from_defs() {
    let (w, id) = stand(vec![
        def(0, "ausaca.1", 1, 0, 0),
        def(0, "ausaca.4", 3, 1, 0),
        def(0, "ausbla.1", 1, 0, 0), // другая панель
        def(1, "ausaca.9", 1, 2, 2), // другая нация
    ]);
    let got = slots_of(&w, id);
    assert_eq!(got.len(), 2, "только апгрейды своей академии: {got:?}");
    assert_eq!((got[0].gx, got[0].gy), (0, 0));
    assert_eq!(got[0].level, 1, "уровень 1 бейджа не рисует");
    assert_eq!((got[1].gx, got[1].gy), (1, 0));
    assert_eq!(got[1].level, 3);
    assert!(matches!(got[0].action, SlotAction::Upgrade(_)));
}

/// `bEnabled = enabled and not done` (player.script:355): выключенный
/// апгрейд и выполненный клетку не занимают (`:1842`).
#[test]
fn disabled_and_done_upgrades_vanish() {
    let locked = UpgradeDef {
        enabled: false,
        ..def(0, "ausaca.2", 2, 1, 1)
    };
    let (mut w, id) = stand(vec![def(0, "ausaca.1", 1, 0, 0), locked]);
    assert_eq!(slots_of(&w, id).len(), 1, "второй ещё не открыт");
    let first = index_of(&w, "ausaca.1");
    sim::upgrade::apply(&mut w, None, 0, first);
    assert!(slots_of(&w, id).is_empty(), "выполненный апгрейд исчезает");
}

#[test]
fn century18_panel_hides_banned_research_and_rejects_stale_click() {
    use sim::start::{deploy, Century18, MatchStart};

    let buildings = ["auscen", "ausaca", "austem", "ausart"]
        .map(|sid| BuildingClass::simple(sid, 1000, Footprint::rect(3, 3)));
    let defs = sim::classgen::build_upgrades(&buildings, &[]);
    let mut w = sim::World::new(1, Map::open(64, 64), Vec::new())
        .with_building_classes(buildings.to_vec())
        .with_upgrades(defs);
    w.set_nation(0, 0);
    w.set_resources(0, [30000, 0, 0, 5000, 2000, 2000]);
    for class in 1..=3 {
        w.place_building(0, class, Map::tile_center(10 + 5 * i32::from(class), 10))
            .unwrap();
    }
    let center = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let age = index_of(&w, "auscen.1");
    let action = SlotAction::Upgrade(age);
    let mut start = MatchStart {
        slots: vec![0],
        ..default()
    };
    let mut ordinary = w.clone();
    deploy(&mut ordinary, 42, &start);
    let cell = slots_of(&ordinary, center)
        .into_iter()
        .find(|s| s.action == action)
        .unwrap();
    assert_eq!((cell.gx, cell.gy), (2, 2));
    assert!(cell.enabled);
    assert_eq!(sim::upgrade::access(&ordinary, 0, age), Access::Ok);

    let mut app = research_input_app(&ordinary);
    app.world_mut().resource_mut::<SelRes>().buildings = vec![center];
    app.update();
    let button = research_button(&mut app, action);
    research_click(&mut app, button, MouseButton::Left, false);
    let commands = app.world().resource::<NetRes>().take_test_commands();
    assert!(matches!(
        commands.as_slice(),
        [Command::Upgrade { buildings, upgrade }] if buildings == &[center] && *upgrade == age
    ));
    for century18 in [Century18::No, Century18::With] {
        let mut world = w.clone();
        start.century18 = century18;
        deploy(&mut world, 42, &start);
        assert_eq!(sim::upgrade::access(&world, 0, age), Access::NotEnabled);
        assert!(slots_of(&world, center).iter().all(|s| s.action != action));
        if century18 == Century18::No {
            // ЛКМ до перестройки сетки проверяет доступ в текущем мире.
            app.insert_resource(NetRes::for_test_world(world));
            research_click(&mut app, button, MouseButton::Left, false);
            assert!(app
                .world()
                .resource::<NetRes>()
                .take_test_commands()
                .is_empty());
        }
    }
}

/// `:1846`: пока апгрейд качается, В ДРУГОЙ постройке его клетки нет, а
/// в СВОЕЙ она остаётся — с прогрессом и без затемнения нехваткой.
#[test]
fn running_upgrade_hides_twin_and_shows_progress() {
    let (mut w, id) = stand(vec![
        def(0, "ausaca.1", 1, 0, 0),
        def(0, "ausaca.4", 1, 1, 0),
    ]);
    let second = w
        .place_building(0, 0, Map::tile_center(20, 20))
        .expect("вторая академия");
    let one = index_of(&w, "ausaca.1");
    w.buildings[id.index as usize].upgrade = Some(UpgradeOrder {
        def: one,
        ticks: 100,
    });
    let here = slots_of(&w, id);
    assert_eq!(here.len(), 2, "в своей постройке обе клетки на месте");
    let running = here
        .iter()
        .find(|s| s.action == SlotAction::Upgrade(one))
        .expect("клетка идущего апгрейда");
    // 320 кадров = 200 тиков, 100 тиков — ровно половина.
    assert_eq!(running.queue.0, Some(0.5));
    assert_eq!(running.dim, 1.0, "у идущего маски нет");
    let other = here
        .iter()
        .find(|s| s.action != SlotAction::Upgrade(one))
        .expect("соседняя клетка");
    assert_eq!(other.dim, 0.25, "остальные под маской «занято» (:1971)");
    let there = slots_of(&w, second);
    assert_eq!(there.len(), 1, "во второй постройке дубля нет");
    assert_eq!(
        there[0].action,
        SlotAction::Upgrade(index_of(&w, "ausaca.4"))
    );
}

// ---- кнопка посева поля ----------------------------------------------

/// Решающая логика кнопки: `field` у МЕЛЬНИЦЫ — посев, у любого другого
/// уклада (и любой другой sid у мельницы) — обычный найм.
#[test]
fn field_slot_of_a_mill_is_seeding_not_hiring() {
    use sim::field::USAGE_MILL;
    assert_eq!(slot_action(USAGE_MILL, "field", 7), SlotAction::SeedField);
    assert_eq!(
        slot_action(USAGE_MILL, "peasant", 7),
        SlotAction::Produce(7),
        "остальная сетка мельницы — найм"
    );
    assert_eq!(
        slot_action(0, "field", 7),
        SlotAction::Produce(7),
        "кнопку заводит только мельница (country.script:3113-3116)"
    );
}

/// Иконка посева гаснет по деньгам, как любая клетка `fixedproduce`:
/// `binsufficient` считается по цене продукта (`showunitcontrol.inc:
/// 1246-1268`, поле исключением не является), и при нехватке альфа 0.4
/// (`:1309-1310`, `:46`). Цена клетки — 5 золота.
#[test]
fn seed_button_dims_when_gold_is_short() {
    let nation = sim::nation::build(0);
    let mill = sim::nation::mill_sid(0);
    let atlas = HudAtlasRes::default();
    let slot = |gold| {
        seed_slot(&nation, &mill, sim::field::USAGE_MILL, false, gold, &atlas)
            .expect("кнопка посева")
    };
    assert_eq!(
        slot(4).blend,
        ALPHA_NO_RES,
        "4 золота — не хватает на клетку"
    );
    assert_eq!(slot(5).blend, 1.0, "ровно цена клетки — кнопка яркая");
    assert_eq!(slot(0).blend, ALPHA_NO_RES);
    assert_eq!(slot(100_000).blend, 1.0);
    // Затемнение «занято» живёт отдельно от альфы (маска апгрейда).
    let busy = seed_slot(&nation, &mill, sim::field::USAGE_MILL, true, 5, &atlas).unwrap();
    assert_eq!((busy.blend, busy.dim), (1.0, 0.25));
    // Не мельница — кнопки нет вовсе.
    assert!(seed_slot(&nation, &mill, 0, false, 5, &atlas).is_none());
}

/// Живые данные: у КАЖДОЙ нации с мельницей в таблице FIXED PRODUCE есть
/// кнопка `field` (`country.script:3113-3116`), и лежит она в клетке
/// (0, 0). Сценарная нация `mis` мельницы не знает вовсе — её пропускаем.
#[test]
fn every_nation_mill_has_the_field_button() {
    let mut seen = 0;
    for n in sim::nation::all() {
        let mill = sim::nation::mill_sid(n.cid);
        if !n.is_member(&mill) {
            continue;
        }
        let fp = n
            .produce_of(&mill)
            .unwrap_or_else(|| panic!("{mill}: нет таблицы найма нации {}", n.sid));
        let slot = fp
            .build
            .iter()
            .find(|s| s.sid == FIELD_SID)
            .unwrap_or_else(|| panic!("{mill}: нет кнопки поля у нации {}", n.sid));
        assert_eq!((slot.x, slot.y), (0, 0), "{mill}: клетка кнопки поля");
        seen += 1;
    }
    assert!(seen >= 20, "мельниц с кнопкой поля всего {seen}");
}

/// Сетка построек берёт класс ГЛАЗАМИ НАЦИИ игрока: живые данные знают
/// `ukrwwa` дважды — украинский (2500 hp, `unit.script:2289`) и общий
/// (1500 hp, `:2287`). Поиск «первый по sid» отдавал бы Украине чужой
/// класс, поэтому [`building_class`] обязана различать их по `cid`.
#[test]
fn palisade_slot_takes_the_nation_variant() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let Ok(bdb) = sim::classgen::BuildingDb::load(&root.join("extracted/buildings.ron")) else {
        return;
    };
    let buildings = sim::classgen::build_buildings(&bdb);
    let w = sim::World::new(1, Map::open(64, 64), Vec::new()).with_building_classes(buildings);
    let ukr = building_class(&w, "ukrwwa", 5).expect("украинский частокол");
    let aus = building_class(&w, "ukrwwa", 0).expect("общий частокол");
    assert_ne!(ukr, aus, "классы разные — иначе нация ни на что не влияет");
    assert_eq!(w.building_classes[ukr as usize].cid, Some(5));
    assert_eq!(w.building_classes[aus as usize].cid, None);
    assert!(
        w.building_classes[ukr as usize].maxhp > w.building_classes[aus as usize].maxhp,
        "у Украины частокол крепче: {} против {}",
        w.building_classes[ukr as usize].maxhp,
        w.building_classes[aus as usize].maxhp
    );
    // Здание без национального варианта одинаково у всех наций.
    let cen = building_class(&w, "auscen", 0);
    assert!(cen.is_some());
    assert_eq!(building_class(&w, "auscen", 5), cen);
    assert_eq!(building_class(&w, "nosuchsid", 0), None);
}

/// Живые классы игры: у мельницы `BuildingClass::produces` ПУСТ (класса
/// юнита `field` не существует — `maxhp = 0`, `usage = 6`, фильтр
/// `classgen::is_ground_combat`), поэтому единственный источник кнопки —
/// [`seed_slot`]. Тест держит эту связку: сломается фильтр ядра — увидим.
#[test]
fn mill_panel_gets_its_only_slot_from_the_nation_table() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let Ok(udb) = sim::classgen::SpecDb::load(&root.join("extracted/units.ron")) else {
        return;
    };
    let Ok(bdb) = sim::classgen::BuildingDb::load(&root.join("extracted/buildings.ron")) else {
        return;
    };
    let mut units = sim::classgen::build(&udb);
    let mut buildings = sim::classgen::build_buildings(&bdb);
    sim::classgen::attach_production(&mut buildings, &mut units);
    assert_eq!(
        sim::classgen::class_index(&units, FIELD_SID),
        None,
        "«поле» — не юнит, класса у него быть не должно"
    );
    let mi = sim::classgen::building_index_for(&buildings, 0, "eurmil").expect("мельница");
    assert_eq!(buildings[mi as usize].usage, sim::field::USAGE_MILL);
    assert!(
        buildings[mi as usize].produces.is_empty(),
        "мельница никого не нанимает — сетка держится на одной кнопке посева"
    );

    let mut w = sim::World::new(1, Map::open(64, 64), units).with_building_classes(buildings);
    w.set_nation(0, 0);
    w.set_resources(0, [100_000; sim::class::NUM_RESOURCES]);
    let id = w
        .place_building(0, mi, Map::tile_center(10, 10))
        .expect("мельница поставлена");
    w.buildings[id.index as usize].built = true;
    let nation = sim::nation::build(0);
    let got = building_slots(
        &w,
        0,
        id,
        std::slice::from_ref(&id),
        &HudAtlasRes::default(),
        Some(&nation),
        6,
    );
    assert_eq!(got.len(), 1, "ровно одна клетка: {got:?}");
    assert_eq!(got[0].action, SlotAction::SeedField);
    assert_eq!((got[0].gx, got[0].gy), (0, 0), "клетка (0,0), :3116");
    assert_eq!(got[0].dim, 1.0, "апгрейдов в мельнице нет — маски тоже");
    assert_eq!(got[0].blend, 1.0, "золота полный банк — кнопка яркая");
    // …а на пустом счету та же клетка гаснет до 0.4.
    w.set_resources(0, [0; sim::class::NUM_RESOURCES]);
    let poor = building_slots(
        &w,
        0,
        id,
        std::slice::from_ref(&id),
        &HudAtlasRes::default(),
        Some(&nation),
        6,
    );
    assert_eq!(poor[0].blend, ALPHA_NO_RES, "нет золота — иконка гаснет");
    w.set_resources(0, [100_000; sim::class::NUM_RESOURCES]);
    // Без справочника нации кнопки нет вовсе — ровно то, что было до
    // пакета: панель мельницы приходила пустой.
    assert!(building_slots(
        &w,
        0,
        id,
        std::slice::from_ref(&id),
        &HudAtlasRes::default(),
        None,
        6
    )
    .is_empty());
}

/// `:1850`: у индивидуального видна ровно одна ступень лестницы —
/// `level = individual.upglevel + 2`.
#[test]
fn individual_upgrade_shows_single_level() {
    let steps: Vec<UpgradeDef> = (1..=6)
        .map(|n| UpgradeDef {
            individual: true,
            ..def(0, &format!("ausaca.{n}"), n + 1, 2, 2)
        })
        .collect();
    let (mut w, id) = stand(steps);
    let got = slots_of(&w, id);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].level, 2, "объект с upglevel = 0 берёт уровень 2");
    w.buildings[id.index as usize].upg_level = 2;
    let got = slots_of(&w, id);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].level, 4);
    // Индивидуальный не блокируется тем, что он же идёт в другой шахте.
    let second = w
        .place_building(0, 0, Map::tile_center(20, 20))
        .expect("вторая постройка");
    let third = index_of(&w, "ausaca.3");
    w.buildings[second.index as usize].upgrade = Some(UpgradeOrder {
        def: third,
        ticks: 50,
    });
    assert_eq!(slots_of(&w, id).len(), 1, "клетка на месте (:1846)");
    w.buildings[second.index as usize].upg_level = 2;
    w.buildings[id.index as usize].upgrade = Some(UpgradeOrder {
        def: third,
        ticks: 100,
    });
    for (selected, expected) in [([id, second], 0.25), ([second, id], 0.5)] {
        let rep = building_rep(&w, &selected).unwrap();
        let slots = upgrade_slots(&w, 0, rep, &selected, &HudAtlasRes::default());
        assert_eq!(slots[0].level, 4);
        assert_eq!(slots[0].queue.0, Some(expected));
    }
}

/// Затемнения — по вердикту ядра: нехватка ресурсов гасит иконку до 0.2
/// (`:1920`, у производства 0.4), невыполненное требование кладёт маску.
#[test]
fn upgrade_shading_follows_core() {
    let pricey = UpgradeDef {
        price: [1_000_000, 0, 0, 0, 0, 0],
        ..def(0, "ausaca.1", 1, 0, 0)
    };
    let gated = UpgradeDef {
        requirements: vec![sim::access::Requirement::building(1)], // кузницы нет
        ..def(0, "ausaca.4", 1, 1, 0)
    };
    let (w, id) = stand(vec![pricey, gated, def(0, "ausaca.8", 1, 2, 0)]);
    let got = slots_of(&w, id);
    assert_eq!(got.len(), 3);
    assert_eq!(got[0].blend, ALPHA_NO_RES_UPGRADE, "не хватает еды");
    assert_eq!(got[0].dim, 1.0);
    assert_eq!(got[1].blend, 1.0, "требование гасят маской, а не альфой");
    assert_eq!(got[1].dim, 0.25);
    assert_eq!((got[2].blend, got[2].dim), (1.0, 1.0), "доступный");
}

/// `:1385-1388`: маска найма ставится по `(curupgsid <> '') or
/// (checkresult <> ok)` — пока в постройке качается апгрейд, гаснет ВСЯ
/// сетка найма, и ровно одной маской 0.75 (яркость клетки 0.25).
#[test]
fn running_upgrade_dims_produce_grid() {
    let classes = sim::scenario::m1_classes();
    let mut aca = BuildingClass::simple("ausaca", 1000, Footprint::rect(3, 3));
    aca.produces = vec![
        sim::production::ProduceEntry::new(0, 0, 0),
        sim::production::ProduceEntry::new(1, 1, 0),
    ];
    let mut w = sim::World::new(1, Map::open(64, 64), classes)
        .with_building_classes(vec![aca])
        .with_upgrades(vec![def(0, "ausaca.1", 1, 0, 1)]);
    w.set_nation(0, 0);
    w.set_resources(0, [100_000; sim::class::NUM_RESOURCES]);
    let id = w
        .place_building(0, 0, Map::tile_center(10, 10))
        .expect("академия поставлена");
    let atlas = HudAtlasRes::default();
    let calm = building_slots(&w, 0, id, std::slice::from_ref(&id), &atlas, None, 6);
    assert_eq!(calm.len(), 2);
    assert!(calm.iter().all(|s| s.dim == 1.0), "без приказа масок нет");
    w.buildings[id.index as usize].upgrade = Some(UpgradeOrder {
        def: index_of(&w, "ausaca.1"),
        ticks: 0,
    });
    let busy = building_slots(&w, 0, id, std::slice::from_ref(&id), &atlas, None, 6);
    assert_eq!(busy.len(), 2);
    assert!(
        busy.iter().all(|s| s.dim == 0.25),
        "идёт апгрейд — одна маска на всю сетку: {busy:?}"
    );
}

// ---- сетка апгрейдов на ЖИВЫХ данных игры ----------------------------

/// Стенд из настоящих таблиц: классы из `extracted`, апгрейды и их эффекты
/// — из справочника наций, тем же вызовом, каким их собирает партия
/// (`scenario.rs:1186`). Игрок 0 — Австрия (`cid = 0`).
///
/// Нет распакованных данных (чужая машина без копии игры) — `None`, тест
/// молча выходит: так же поступают соседние тесты живых классов.
pub(super) fn live_world() -> Option<sim::World> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let udb = sim::classgen::SpecDb::load(&root.join("extracted/units.ron")).ok()?;
    let bdb = sim::classgen::BuildingDb::load(&root.join("extracted/buildings.ron")).ok()?;
    let mut units = sim::classgen::build(&udb);
    let mut buildings = sim::classgen::build_buildings(&bdb);
    sim::classgen::attach_production(&mut buildings, &mut units);
    let upgrades = sim::classgen::build_upgrades(&buildings, &units);
    let mut w = sim::World::new(2, Map::open(96, 96), units)
        .with_building_classes(buildings)
        .with_upgrades(upgrades)
        .with_upgrade_effects(sim::classgen::build_upgrade_effects());
    w.set_nation(0, 0);
    w.set_resources(0, [100_000; sim::class::NUM_RESOURCES]);
    Some(w)
}

/// Достроенное здание нации 0 по sid.
pub(super) fn live_place(w: &mut sim::World, sid: &str, tx: i32, ty: i32) -> BuildingId {
    let class = sim::classgen::building_index_for(&w.building_classes, 0, sid)
        .unwrap_or_else(|| panic!("{sid}: класса нет"));
    let id = w
        .place_building(0, class, Map::tile_center(tx, ty))
        .unwrap_or_else(|_| panic!("{sid}: не поставился"));
    w.buildings[id.index as usize].built = true;
    id
}

fn live_index(w: &sim::World, sid: &str) -> u16 {
    sim::upgrade::def_index(&w.upgrade_defs, 0, sid)
        .unwrap_or_else(|| panic!("{sid}: нет в таблице апгрейдов"))
}

pub(super) fn panel_app(w: &sim::World, atlas: HudAtlasRes) -> App {
    let mut game = Game::new();
    game.side = Some(0);
    game.buildings = client::logic::view_buildings(w);
    let mut app = App::new();
    app.insert_resource(game)
        .insert_resource(atlas)
        .insert_resource(UiFont(Handle::default()))
        .insert_resource(UiSerif(None))
        .init_resource::<PanelRes>()
        .init_resource::<SelRes>()
        .init_resource::<crate::input::OrderModes>()
        .init_resource::<crate::resbar::IdleRes>()
        .init_resource::<Assets<Image>>()
        .add_systems(Update, systems::update);
    app.world_mut().spawn((UnitPanelRoot, Node::default()));
    app.world_mut().spawn(Window {
        resolution: (1280, 720).into(),
        ..default()
    });
    app
}

pub(super) fn panel_frame(
    app: &mut App,
    w: &sim::World,
    ids: &[BuildingId],
    action: SlotAction,
) -> Option<GridSlot> {
    let world = app.world_mut();
    world.insert_resource(NetRes::for_test_world(w.clone()));
    world.resource_mut::<SelRes>().buildings = ids.to_vec();
    app.update();
    let world = app.world_mut();
    world
        .query::<&GridSlot>()
        .iter(world)
        .find(|s| s.action == action)
        .copied()
}

#[test]
fn live_damage_research_bar_follows_selection_and_ticks() {
    let (Some(mut w), Some(atlas)) = (live_world(), super::tests_catalog::live_atlas()) else {
        assert!(std::env::var_os("REQUIRE_AUSTRIA_CATALOG").is_none());
        return;
    };
    let a = live_place(&mut w, "ausbar", 10, 10);
    let b = live_place(&mut w, "ausbar", 20, 20);
    live_place(&mut w, "ausbla", 30, 30);
    let def = live_index(&w, "ausbar.pikeman.1.1");
    let duration = w.upgrade_defs[def as usize].ticks();
    let mut app = panel_app(&w, atlas);
    let action = SlotAction::Upgrade(def);
    let mut check = |w: &sim::World, ids: &[BuildingId], width: Option<f32>| {
        let cell = panel_frame(&mut app, w, ids, action);
        if ids == [b] {
            assert!(cell.is_none());
            return;
        }
        let cell = cell.expect("кнопка урона пикинёра");
        assert_eq!((cell.gx, cell.gy), (0, 1));
        assert!(cell.enabled);
        assert_eq!(cell.blend, 1.0);
        let world = app.world_mut();
        let (_, frame, node, children) = world
            .query::<(&SlotOverlay, &Visibility, &Node, &Children)>()
            .iter(world)
            .find(|(o, ..)| o.index == cell.index && o.kind == OverlayKind::Progress)
            .unwrap();
        assert_eq!(*frame, visible(width.is_some()));
        assert_eq!((node.left, node.top), (Val::Px(2.0), Val::Px(38.0)));
        assert_eq!((node.width, node.height), (Val::Px(42.0), Val::Px(6.0)));
        let bg = world.get::<Node>(children[0]).unwrap();
        assert_eq!((bg.width, bg.height), (Val::Px(40.0), Val::Px(4.0)));
        let meter = children[1];
        let fill = width.unwrap_or_default();
        assert_eq!(world.get::<Node>(meter).unwrap().width, Val::Px(fill));
        assert_eq!(
            *world.get::<Visibility>(meter).unwrap(),
            visible(fill > 0.0)
        );
        assert!(world.get::<ImageNode>(meter).unwrap().rect.is_some());
        println!("tick={} selection={ids:?} frame={width:?}", w.tick);
    };
    check(&w, &[a], None);
    w.set_resources(0, w.upgrade_defs[def as usize].price);
    let start = Command::Upgrade {
        buildings: vec![a],
        upgrade: def,
    };
    w.step(std::slice::from_ref(&start));
    assert!(!sim::upgrade::can_afford(&w, 0, def));
    check(&w, &[a], Some(meter_width(Some(1.0 / duration as f32))));
    let mut zero = w.clone();
    zero.buildings[a.index as usize]
        .upgrade
        .as_mut()
        .unwrap()
        .ticks = 0;
    check(&zero, &[a], Some(0.0));
    for _ in 1..duration / 2 {
        w.step(&[]);
    }
    check(&w, &[a], Some(20.0));
    check(&w, &[b], None);
    check(&w, &[a, b], Some(20.0));
    check(&w, &[b, a], Some(20.0));
    for _ in duration / 2..duration * 3 / 4 {
        w.step(&[]);
    }
    check(&w, &[a], Some(30.0));
    w.step(&[Command::CancelUpgrade { buildings: vec![a] }]);
    assert!(w.building(a).unwrap().upgrade.is_none());
    check(&w, &[a], None);
    w.step(&[start]);
    for _ in 1..duration {
        w.step(&[]);
    }
    assert!(panel_frame(&mut app, &w, &[a], action).is_none());
    let next = live_index(&w, "ausbar.pikeman.1.2");
    let next = panel_frame(&mut app, &w, &[a], SlotAction::Upgrade(next)).unwrap();
    assert_eq!((next.gx, next.gy), (0, 1));
}

/// Виртуальное окно и штатная раскладка UI, без Winit, GPU и профиля игрока.
fn research_input_app(w: &sim::World) -> App {
    use bevy::camera::{CameraProjection, ComputedCameraValues, RenderTargetInfo};
    use bevy::window::PrimaryWindow;

    let mut game = Game::new();
    game.side = Some(0);
    game.stage = sim::MatchStage::Running;
    game.buildings = client::logic::view_buildings(w);
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        bevy::input::InputPlugin,
        WindowPlugin::default(),
        AssetPlugin::default(),
        ImagePlugin::default(),
        bevy::mesh::MeshPlugin,
        bevy::camera::CameraPlugin,
        bevy::text::TextPlugin,
        bevy::ui::UiPlugin,
        DefaultPickingPlugins,
    ))
    // Между нажатиями проходит 0.5 с, на границе окна двойного клика.
    .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        std::time::Duration::from_millis(250),
    ))
    .insert_resource(game)
    .insert_resource(NetRes::for_test_world(w.clone()))
    .insert_resource(UiFont(default()))
    .insert_resource(UiSerif(None))
    .init_resource::<Assets<TextureAtlasLayout>>()
    .init_resource::<HudAtlasRes>()
    .init_resource::<PanelRes>()
    .init_resource::<SelRes>()
    .init_resource::<LogRes>()
    .init_resource::<PauseRes>()
    .init_resource::<crate::pause::trade::Dialog>()
    .init_resource::<crate::settings::SettingsScreen>()
    .init_resource::<crate::settings::GameOptions>()
    .init_resource::<crate::sound::UiSoundQueue>()
    .init_resource::<crate::resbar::IdleRes>()
    .init_resource::<crate::resbar::UiHover>()
    .init_resource::<crate::input::FiredShortcuts>()
    .init_resource::<crate::input::OrderModes>()
    .init_resource::<crate::order_feedback::OrderBrush>()
    .init_resource::<crate::fow::FowRes>()
    .init_resource::<crate::camera::CamRig>()
    .add_systems(Startup, tree::setup)
    .add_systems(
        Update,
        (
            crate::resbar::hover,
            systems::click,
            crate::input::select_system,
            systems::update,
        )
            .chain(),
    );
    let world = app.world_mut();
    let size = UVec2::new(1280, 720);
    world
        .query_filtered::<&mut Window, With<PrimaryWindow>>()
        .single_mut(world)
        .unwrap()
        .resolution = (size.x, size.y).into();
    let mut projection = PerspectiveProjection::default();
    projection.update(size.x as f32, size.y as f32);
    let camera = || Camera {
        computed: ComputedCameraValues {
            target_info: Some(RenderTargetInfo {
                physical_size: size,
                scale_factor: 1.0,
            }),
            clip_from_view: projection.get_clip_from_view(),
            ..default()
        },
        ..default()
    };
    world.spawn((Camera2d, bevy::ui::IsDefaultUiCamera, camera()));
    world.spawn((
        Camera3d::default(),
        camera(),
        Transform::from_xyz(15., 40., 15.).looking_at(Vec3::new(15., 0., 15.), Vec3::NEG_Z),
    ));
    app.update();
    app
}

fn research_click(app: &mut App, point: Vec2, button: MouseButton, shift: bool) {
    use bevy::input::{
        keyboard::{Key, KeyboardInput, NativeKey},
        mouse::MouseButtonInput,
        ButtonState,
    };
    use bevy::window::PrimaryWindow;

    let world = app.world_mut();
    let window = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap();
    world
        .get_mut::<Window>(window)
        .unwrap()
        .set_cursor_position(Some(point));
    for state in [ButtonState::Pressed, ButtonState::Released] {
        let world = app.world_mut();
        if shift {
            world.write_message(KeyboardInput {
                key_code: KeyCode::ShiftLeft,
                logical_key: Key::Unidentified(NativeKey::Unidentified),
                state,
                text: None,
                repeat: false,
                window,
            });
        }
        world.write_message(MouseButtonInput {
            window,
            state,
            button,
        });
        app.update();
    }
}

fn research_button(app: &mut App, action: SlotAction) -> Vec2 {
    let world = app.world_mut();
    world
        .query::<(&GridSlot, &UiGlobalTransform)>()
        .iter(world)
        .find(|(slot, _)| slot.action == action)
        .unwrap()
        .1
        .translation
}

fn research_bar(app: &mut App, action: SlotAction, ids: &[BuildingId], width: Option<f32>) {
    let world = app.world_mut();
    assert_eq!(world.resource::<SelRes>().buildings, ids);
    let cell = world
        .query::<&GridSlot>()
        .iter(world)
        .find(|slot| slot.action == action)
        .copied();
    println!("selection={ids:?} cell={} fill={width:?}", cell.is_some());
    let Some(width) = width else {
        assert!(cell.is_none());
        return;
    };
    let cell = cell.unwrap();
    assert!(cell.enabled);
    assert_eq!(cell.blend, 1.0);
    let (_, frame, visibility) = world
        .query::<(&SlotOverlay, &ComputedNode, &InheritedVisibility)>()
        .iter(world)
        .find(|(o, ..)| o.index == cell.index && o.kind == OverlayKind::Progress)
        .unwrap();
    assert!(visibility.get());
    assert_eq!(frame.size(), Vec2::new(42., 6.));
    let (_, fill, visibility) = world
        .query::<(&SlotMeter, &ComputedNode, &InheritedVisibility)>()
        .iter(world)
        .find(|(meter, ..)| meter.0 == cell.index)
        .unwrap();
    assert_eq!(visibility.get(), width > 0.);
    assert_eq!(fill.size(), Vec2::new(width, 4.));
}

#[test]
fn live_research_group_pointer_orders() {
    let Some(mut initial) = live_world() else {
        assert!(std::env::var_os("REQUIRE_AUSTRIA_CATALOG").is_none());
        return;
    };
    let a = live_place(&mut initial, "ausbar", 10, 10);
    let b = live_place(&mut initial, "ausbar", 20, 20);
    live_place(&mut initial, "ausbla", 30, 30);
    initial.buildings[b.index as usize].hp /= 2;
    let def = live_index(&initial, "ausbar.pikeman.1.1");
    let duration = initial.upgrade_defs[def as usize].ticks();
    let action = SlotAction::Upgrade(def);
    for ids in [[a, b], [b, a]] {
        let mut w = initial.clone();
        let mut app = research_input_app(&w);
        let world = app.world_mut();
        let (camera, tf) = world
            .query_filtered::<(&Camera, &GlobalTransform), With<Camera3d>>()
            .single(world)
            .unwrap();
        let [first, second] = ids.map(|id| {
            let pos = w.building(id).unwrap().pos();
            camera
                .world_to_viewport(tf, Vec3::new(pos.x.to_num(), 0., pos.y.to_num()))
                .unwrap()
        });
        research_click(&mut app, first, MouseButton::Left, false);
        research_click(&mut app, second, MouseButton::Left, true);
        assert_eq!(app.world().resource::<SelRes>().buildings, ids);
        let button = research_button(&mut app, action);
        research_click(&mut app, button, MouseButton::Left, false);
        let commands = app.world().resource::<NetRes>().take_test_commands();
        assert!(
            matches!(&commands[..], [Command::Upgrade { buildings, upgrade }] if buildings == &ids && *upgrade == def)
        );
        w.step(&commands);
        let [active, free] = ids;
        assert_eq!(w.building(active).unwrap().upgrade.unwrap().def, def);
        assert!(w.building(free).unwrap().upgrade.is_none());
        for _ in 1..duration / 2 {
            w.step(&[]);
        }
        app.insert_resource(NetRes::for_test_world(w.clone()));
        app.update();
        research_bar(&mut app, action, &ids, Some(20.));
        let world = app.world_mut();
        let hp = world
            .query_filtered::<&Node, With<HpMeter>>()
            .single(world)
            .unwrap();
        let building = w.building(free).unwrap();
        let max = w.building_classes[building.class as usize].maxhp;
        assert_eq!(hp.width, Val::Px(tree::hp_width(building.hp, max)));
        research_click(&mut app, second, MouseButton::Left, false);
        research_bar(&mut app, action, &[free], None);
        research_click(&mut app, first, MouseButton::Left, true);
        research_bar(&mut app, action, &[free, active], Some(20.));
        research_click(&mut app, first, MouseButton::Left, false);
        research_bar(&mut app, action, &[active], Some(20.));
        research_click(&mut app, second, MouseButton::Left, true);
        research_bar(&mut app, action, &ids, Some(20.));

        let button = research_button(&mut app, action);
        research_click(&mut app, button, MouseButton::Right, false);
        let cancel = app.world().resource::<NetRes>().take_test_commands();
        assert!(
            matches!(&cancel[..], [Command::CancelUpgrade { buildings }] if buildings == &[active])
        );
        w.step(&cancel);
        assert!(w.building(active).unwrap().upgrade.is_none());
        app.insert_resource(NetRes::for_test_world(w.clone()));
        app.update();
        assert_eq!(app.world().resource::<SelRes>().buildings, ids);
        let world = app.world_mut();
        let index = world
            .query::<&GridSlot>()
            .iter(world)
            .find(|slot| slot.action == action)
            .unwrap()
            .index;
        let (_, frame, visibility) = world
            .query::<(&SlotOverlay, &Visibility, &InheritedVisibility)>()
            .iter(world)
            .find(|(o, ..)| o.index == index && o.kind == OverlayKind::Progress)
            .unwrap();
        assert_eq!(*frame, Visibility::Hidden);
        assert!(!visibility.get());

        research_click(&mut app, button, MouseButton::Left, false);
        let restart = app.world().resource::<NetRes>().take_test_commands();
        w.step(&restart);
        assert_eq!(w.building(active).unwrap().upgrade.unwrap().def, def);
        for _ in 1..duration {
            w.step(&[]);
        }
        app.insert_resource(NetRes::for_test_world(w));
        app.update();
        research_bar(&mut app, action, &ids, None);
        let next = live_index(&initial, "ausbar.pikeman.1.2");
        let world = app.world_mut();
        assert!(world
            .query::<&GridSlot>()
            .iter(world)
            .any(|s| s.action == SlotAction::Upgrade(next)));
    }
}

/// Мельница Австрии на живых данных: одна кнопка первого уровня в клетке
/// (2,2) ценой 750 еды и 250 золота (country.script:3454), гейт по цене
/// (`:1920`, `:1939`) и открытие второго уровня связью `eurmil.1 →
/// eurmil.2` (country.script:3453) с требованием XVIII века
/// (country.script:3466).
#[test]
fn live_mill_upgrade_gates_on_price_and_link() {
    let Some(mut w) = live_world() else {
        return;
    };
    let mill = live_place(&mut w, "eurmil", 10, 10);
    let atlas = HudAtlasRes::default();
    let one = live_index(&w, "eurmil.1");
    let two = live_index(&w, "eurmil.2");
    assert_eq!(w.upgrade_defs[one as usize].price, [750, 0, 0, 250, 0, 0]);

    // Ровно на цену — кнопка яркая и живая.
    w.set_resources(0, [750, 0, 0, 250, 0, 0]);
    let got = upgrade_slots(&w, 0, mill, &[mill], &atlas);
    assert_eq!(got.len(), 1, "второй уровень ещё закрыт: {got:?}");
    assert_eq!((got[0].gx, got[0].gy), (2, 2));
    assert_eq!(got[0].action, SlotAction::Upgrade(one));
    assert_eq!(got[0].blend, 1.0);
    assert!(got[0].enabled);

    // Единица еды меньше — иконка гаснет до 0.2, кнопка выключается.
    w.set_resources(0, [749, 0, 0, 250, 0, 0]);
    let poor = upgrade_slots(&w, 0, mill, &[mill], &atlas);
    assert_eq!(poor[0].blend, ALPHA_NO_RES_UPGRADE);
    assert_eq!(poor[0].dim, 1.0, "нехватка денег маску не кладёт");
    assert!(!poor[0].enabled);

    // Первый выполнен — он исчезает, связь открывает второй, но XVIII века
    // нет: клетка под маской требований.
    w.set_resources(0, [100_000; sim::class::NUM_RESOURCES]);
    sim::upgrade::apply(&mut w, None, 0, one);
    let after = upgrade_slots(&w, 0, mill, &[mill], &atlas);
    assert_eq!(after.len(), 1, "на месте первого стоит второй: {after:?}");
    assert_eq!(after[0].action, SlotAction::Upgrade(two));
    assert_eq!(after[0].level, 2, "бейдж второго уровня");
    assert_eq!(after[0].dim, 0.25, "нет auscen.1 — маска требований");
    assert!(
        after[0].enabled,
        "денег хватает — кнопка живая, отказ даёт гейт вердикта \
         (eventunitcontrol.inc:546)"
    );

    // XVIII век исследован — маска снимается.
    let cen = live_index(&w, "auscen.1");
    sim::upgrade::apply(&mut w, None, 0, cen);
    let open = upgrade_slots(&w, 0, mill, &[mill], &atlas);
    assert_eq!(open[0].dim, 1.0);
    assert_eq!(open[0].blend, 1.0, "25600/3350/2000 при банке 100000");
}

/// Казарма Австрии: включённых апгрейдов ровно ДЕВЯТЬ — первые ступени
/// девяти веток (`AddUpgradePack`, country.script:920: `enabled = (j=0)`),
/// все с бейджем 2 и в клетках спеки §8.3. Требования — кузница у шести и
/// академия у трёх (country.script:930): пока их нет, клетки под маской.
#[test]
fn live_barracks_shows_nine_first_steps() {
    let Some(mut w) = live_world() else {
        return;
    };
    let bar = live_place(&mut w, "ausbar", 10, 10);
    let atlas = HudAtlasRes::default();
    let got = upgrade_slots(&w, 0, bar, &[bar], &atlas);
    assert_eq!(got.len(), 9, "девять первых ступеней: {got:?}");
    assert!(got.iter().all(|s| s.level == 2), "все — уровень 2");
    assert!(got.iter().all(|s| s.dim == 0.25), "ни кузницы, ни академии");
    let mut cells: Vec<(i8, u8)> = got.iter().map(|s| (s.gx, s.gy)).collect();
    cells.sort_unstable();
    assert_eq!(
        cells,
        vec![
            (0, 1),
            (0, 2),
            (1, 1),
            (1, 2),
            (2, 1),
            (2, 2),
            (4, 2),
            (5, 1),
            (5, 2)
        ],
        "раскладка паков: пикинёр x=0, мечник x=1, мушкетёр x=2, \
         барабанщик x=4 y=2, офицер x=5"
    );

    // Кузница снимает маску с шести клеток из девяти.
    live_place(&mut w, "ausbla", 20, 20);
    let with_bla = upgrade_slots(&w, 0, bar, &[bar], &atlas);
    assert_eq!(with_bla.iter().filter(|s| s.dim == 1.0).count(), 6);
    live_place(&mut w, "ausaca", 30, 30);
    let with_aca = upgrade_slots(&w, 0, bar, &[bar], &atlas);
    assert!(with_aca.iter().all(|s| s.dim == 1.0), "все требования есть");

    // Лестница: выполненная первая ступень уступает клетку второй.
    let step1 = live_index(&w, "ausbar.pikeman.1.1");
    let step2 = live_index(&w, "ausbar.pikeman.1.2");
    sim::upgrade::apply(&mut w, None, 0, step1);
    let next = upgrade_slots(&w, 0, bar, &[bar], &atlas);
    assert_eq!(next.len(), 9, "число клеток не изменилось");
    let cell = next
        .iter()
        .find(|s| (s.gx, s.gy) == (0, 1))
        .expect("клетка урона пикинёра");
    assert_eq!(cell.action, SlotAction::Upgrade(step2));
    assert_eq!(cell.level, 3, "бейдж третьего уровня");
}

/// Сцена Naval-academy. Прусская верфь, первая лодка, 600 дерева и 40 секунд.
#[test]
#[ignore = "Naval-academy: нужны GPU, таблицы и каталог игры"]
fn render_naval_academy_fishboat_hint() {
    let mut world = live_world().unwrap();
    let cid = sim::nation::COUNTRY_SIDS
        .iter()
        .position(|&sid| sid == "pru")
        .unwrap() as u8;
    world.set_nation(0, cid);
    let class = sim::classgen::building_index_for(&world.building_classes, cid, "eurpor").unwrap();
    let port = world
        .place_building_forced(0, class, Map::tile_center(40, 40))
        .unwrap();
    world.buildings[port.index as usize].built = true;
    let mut game = Game::new();
    game.side = Some(0);
    game.stage = sim::MatchStage::Running;
    game.buildings = client::logic::view_buildings(&world);
    let mut sel = SelRes::default();
    sel.buildings.push(port);
    render_naval_panel(world, game, sel, Vec2::new(244., 1290.), "Naval-academy");
}

/// N-C152. Одна и та же панель до заказа и после 313 шагов.
#[test]
#[ignore = "Naval-ferry: нужны GPU, таблицы и каталог игры"]
fn render_naval_ferry_upgrade() {
    let mut world = live_world().unwrap();
    let cid = sim::nation::COUNTRY_SIDS
        .iter()
        .position(|&sid| sid == "pru")
        .unwrap() as u8;
    world.set_nation(0, cid);
    let age = sim::upgrade::def_index(&world.upgrade_defs, cid, "prucen.1").unwrap();
    sim::upgrade::apply(&mut world, None, 0, age);
    let class = world
        .classes
        .iter()
        .position(|cl| cl.sid == "ferry")
        .unwrap() as u16;
    let ferry = world.spawn(0, class, Map::tile_center(40, 40));
    let upgrade = sim::upgrade::def_index(&world.upgrade_defs, cid, "ferry.1").unwrap();
    for scene in ["Naval-ferry", "Naval-ferry-done"] {
        let mut game = Game::new();
        game.side = Some(0);
        game.stage = sim::MatchStage::Running;
        game.units = client::logic::view_units(&world);
        let mut sel = SelRes::default();
        sel.current.push(ferry);
        render_naval_panel(world.clone(), game, sel, Vec2::new(1800., 600.), scene);
        if scene == "Naval-ferry" {
            world.step(&[Command::UpgradeUnit {
                units: vec![ferry],
                upgrade,
            }]);
            for _ in 1..313 {
                world.step(&[]);
            }
            assert_eq!(world.unit(ferry).unwrap().add_transport, 200);
        }
    }
}

fn render_naval_panel(world: sim::World, game: Game, sel: SelRes, cursor: Vec2, scene: &str) {
    use bevy::camera::RenderTarget;
    use bevy::render::render_resource::{TextureFormat, TextureUsages};
    use bevy::render::view::screenshot::{save_to_disk, Screenshot, ScreenshotCaptured};
    use bevy::ui::IsDefaultUiCamera;
    use bevy::window::PrimaryWindow;
    use std::time::{Duration, Instant};

    let size = UVec2::new(5120, 1417);
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: bevy::window::ExitCondition::DontExit,
                ..default()
            })
            .disable::<bevy::winit::WinitPlugin>()
            .disable::<bevy::log::LogPlugin>()
            .disable::<bevy::audio::AudioPlugin>(),
    );
    app.add_plugins(crate::render::tone::TonePlugin);
    let mut window = Window {
        resolution: (size.x, size.y).into(),
        ..default()
    };
    window.set_cursor_position(Some(cursor));
    app.world_mut().spawn((window, PrimaryWindow));
    let dir = importer::find_game_dir(None).unwrap();
    ui::insert_font(&mut app);
    crate::bitfont::insert_fonts(&mut app, Some(&dir));
    app.insert_resource(HudAtlasRes::load(Some(&dir)))
        .insert_resource(NetRes::for_test_world(world))
        .insert_resource(game)
        .insert_resource(sel)
        .init_resource::<PanelRes>()
        .init_resource::<crate::input::OrderModes>()
        .init_resource::<crate::resbar::UiHover>()
        .init_resource::<crate::resbar::IdleRes>()
        .init_resource::<crate::hint::HintRes>()
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            Duration::from_millis(25),
        ))
        .add_systems(Startup, tree::setup)
        .add_systems(
            Update,
            (
                systems::update,
                crate::hint::hover,
                crate::bitfont::rebuild,
                crate::hint::fade,
            )
                .chain(),
        );
    let mut image = Image::new_target_texture(size.x, size.y, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    app.world_mut().spawn((
        Camera2d,
        CompositingSpace::Srgb,
        IsDefaultUiCamera,
        RenderTarget::Image(target.clone().into()),
    ));
    while app.plugins_state() == bevy::app::PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    for _ in 0..50 {
        app.update();
        std::thread::sleep(Duration::from_millis(10));
    }
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../asset-cache/reference/{scene}.ours.png"));
    let (tx, rx) = std::sync::mpsc::channel();
    app.world_mut()
        .spawn(Screenshot::image(target))
        .observe(save_to_disk(out))
        .observe(move |_: On<ScreenshotCaptured>| {
            tx.send(()).unwrap();
        });
    let start = Instant::now();
    while rx.try_recv().is_err() {
        app.update();
        assert!(start.elapsed() < Duration::from_secs(60));
    }
}

/// Naval-academy: две страны, общий класс порта, разные цены при одном запасе.
#[test]
fn naval_academy_research_and_fishboat_hints_follow_the_selected_country() {
    let Some(mut w) = live_world() else {
        return;
    };
    w.set_nation(1, 1);
    let local = live_place(&mut w, "ausaca", 10, 10);
    let class = sim::classgen::building_index_for(&w.building_classes, 0, "eurpor").unwrap();
    let port = w
        .place_building_forced(0, class, Map::tile_center(10, 30))
        .unwrap();
    w.buildings[port.index as usize].built = true;
    let capture = |w: &mut sim::World, sid: &str, y| {
        let class = sim::classgen::building_index_for(&w.building_classes, 1, sid).unwrap();
        let id = w
            .place_building_forced(1, class, Map::tile_center(40, y))
            .unwrap();
        // unit.script:2153, building.inc/nothing.inc:298–311. Академия
        // захватывается готовой, верфь — до достройки.
        let building = &mut w.buildings[id.index as usize];
        building.built = w.building_classes[class as usize].bcapture;
        building.capture_timer = 1;
        let soldier = w
            .classes
            .iter()
            .position(|cl| cl.bcancapture() && !cl.is_water())
            .unwrap();
        w.spawn(0, soldier as u16, Map::tile_center(43, y));
        w.step(&[]);
        let building = w.building(id).unwrap();
        assert_eq!((building.owner, building.cid), (0, 1));
        w.buildings[id.index as usize].built = true;
        id
    };
    let foreign = capture(&mut w, "fraaca", 10);
    let aus = live_index(&w, "ausaca.7");
    let fra = sim::upgrade::def_index(&w.upgrade_defs, 1, "fraaca.7").unwrap();
    let atlas = HudAtlasRes::default();
    let action = SlotAction::Upgrade(fra);
    let missing = slots_of(&w, foreign)
        .into_iter()
        .find(|s| s.action == action)
        .unwrap();
    assert_eq!((missing.gx, missing.gy, missing.dim), (2, 0, 0.25));
    assert!(upgrade_hint(&w, 0, fra, &atlas).contains("Требуются здания%color(FFFFFF)%\r\neurpor"));
    assert!(slots_of(&w, local)
        .iter()
        .any(|s| s.action == SlotAction::Upgrade(aus) && s.dim == 1.));

    let other_port = capture(&mut w, "eurpor", 30);
    let mut app = research_input_app(&w);
    for pair in [
        [local, foreign],
        [foreign, local],
        [port, other_port],
        [other_port, port],
    ] {
        app.world_mut().resource_mut::<SelRes>().buildings = pair.to_vec();
        app.update();
        let world = app.world_mut();
        let slots: Vec<_> = world.query::<&GridSlot>().iter(world).collect();
        assert_eq!(slots.len(), 2);
        assert!(slots
            .iter()
            .all(|s| matches!(s.action, SlotAction::SelectBuildingType(_))));
    }

    let wood = sim::economy::RES_WOOD as usize;
    let gold = sim::economy::RES_GOLD as usize;
    let mut stock = [0; sim::class::NUM_RESOURCES];
    stock[wood] = 7799;
    stock[gold] = 1110;
    w.set_resources(0, stock);
    let poor = panel_frame(&mut app, &w, &[foreign], action).unwrap();
    assert_eq!((poor.enabled, poor.blend), (false, ALPHA_NO_RES_UPGRADE));
    assert!(upgrade_hint(&w, 0, fra, &atlas).contains("%color(FF0000)%7800   "));
    stock[wood] += 1;
    w.set_resources(0, stock);
    let slot = panel_frame(&mut app, &w, &[foreign], action).unwrap();
    assert!(slot.enabled);
    let point = research_button(&mut app, action);
    research_click(&mut app, point, MouseButton::Left, false);
    let commands = app.world().resource::<NetRes>().take_test_commands();
    assert!(
        matches!(&commands[..], [Command::Upgrade { buildings, upgrade }] if buildings == &[foreign] && *upgrade == fra)
    );
    w.step(&commands);
    assert_eq!(w.resources(0), [0; sim::class::NUM_RESOURCES]);
    let progress = panel_frame(&mut app, &w, &[foreign], action).unwrap();
    assert!(progress.enabled);
    app.update();
    let point = research_button(&mut app, action);
    research_click(&mut app, point, MouseButton::Right, false);
    let cancel = app.world().resource::<NetRes>().take_test_commands();
    assert!(
        matches!(&cancel[..], [Command::CancelUpgrade { buildings }] if buildings == &[foreign])
    );
    w.step(&cancel);
    // Возврат попадает в setres сразу, в тратимую казну — на WriteRes.
    assert_eq!(w.pending_resources(0), stock);
    w.step(&[]);
    assert_eq!(w.resources(0), stock);
    assert!(w.building(foreign).unwrap().upgrade.is_none());
    let mut reversed = w.clone();
    reversed.step(&commands);
    for _ in 1..313 {
        reversed.step(&[]);
    }
    assert!(panel_frame(&mut app, &reversed, &[foreign], action).is_none());

    let boat = w
        .classes
        .iter()
        .position(|cl| cl.sid == "fishboat")
        .unwrap() as u16;
    let check = |app: &mut App, w: &sim::World, id, value, color, blend| {
        let slot = panel_frame(app, w, &[id], SlotAction::Produce(boat)).unwrap();
        assert_eq!((slot.enabled, slot.blend), (true, blend));
        let world = app.world();
        let hint = slot
            .hint(
                world.resource::<Game>(),
                world.resource::<NetRes>(),
                Some(world.resource::<SelRes>()),
                &atlas,
            )
            .unwrap();
        assert!(
            hint.contains(&format!(
                "%color(FFFFFF)%Дерево: %color({color})%{value}   %color(FFFFFF)%"
            )),
            "{hint}"
        );
        assert!(hint.contains("Время: %color(FFAA00)%40   "), "{hint}");
    };
    stock[wood] = 90;
    reversed.set_resources(0, stock);
    check(&mut app, &reversed, port, 600, HEX_RED, ALPHA_NO_RES);
    check(&mut app, &reversed, other_port, 90, HEX_ORANGE, 1.);
    sim::upgrade::apply(&mut w, None, 0, aus);
    w.set_resources(0, stock);
    check(&mut app, &w, port, 90, HEX_ORANGE, 1.);
    check(&mut app, &w, other_port, 600, HEX_RED, ALPHA_NO_RES);
    let mut hiring = w.clone();
    for (id, remaining) in [(other_port, 90), (port, 0)] {
        let action = SlotAction::Produce(boat);
        panel_frame(&mut app, &hiring, &[id], action).unwrap();
        app.update();
        let point = research_button(&mut app, action);
        research_click(&mut app, point, MouseButton::Left, false);
        let commands = app.world().resource::<NetRes>().take_test_commands();
        assert!(
            matches!(&commands[..], [Command::Produce { buildings, class, amount: 1 }] if buildings == &[id] && *class == boat)
        );
        hiring.step(&commands);
        assert_eq!(hiring.resources(0)[wood], remaining);
        assert_eq!(
            hiring.building(id).unwrap().orders.is_empty(),
            remaining != 0
        );
    }
    w.spawn(0, boat, Map::tile_center(8, 50));
    check(&mut app, &w, port, 94, HEX_RED, ALPHA_NO_RES);
    sim::upgrade::apply(&mut w, None, 0, fra);
    check(&mut app, &w, other_port, 90, HEX_ORANGE, 1.);
}

/// Академия Австрии: 36 апгрейдов, все включены изначально (§7.3), клетки
/// не сталкиваются. Лечение `ausaca.26` СВЯЗАНО САМО НА СЕБЯ
/// (country.script:3473) — после выполнения кнопка остаётся, а обычный
/// `ausaca.1` исчезает.
#[test]
fn live_academy_healing_repeats_and_others_vanish() {
    let Some(mut w) = live_world() else {
        return;
    };
    let aca = live_place(&mut w, "ausaca", 10, 10);
    let atlas = HudAtlasRes::default();
    let got = upgrade_slots(&w, 0, aca, &[aca], &atlas);
    assert_eq!(got.len(), 36, "все апгрейды академии на месте");
    let mut cells: Vec<(i8, u8)> = got.iter().map(|s| (s.gx, s.gy)).collect();
    cells.sort_unstable();
    let unique = cells.len();
    cells.dedup();
    assert_eq!(cells.len(), unique, "две иконки в одной клетке");

    let heal = live_index(&w, "ausaca.26");
    let food = live_index(&w, "ausaca.1");
    sim::upgrade::apply(&mut w, None, 0, heal);
    let after = upgrade_slots(&w, 0, aca, &[aca], &atlas);
    assert!(
        after.iter().any(|s| s.action == SlotAction::Upgrade(heal)),
        "связь на себя вернула кнопку лечения"
    );
    sim::upgrade::apply(&mut w, None, 0, food);
    let after = upgrade_slots(&w, 0, aca, &[aca], &atlas);
    assert!(
        !after.iter().any(|s| s.action == SlotAction::Upgrade(food)),
        "выполненный `ausaca.1` из сетки ушёл"
    );
    assert_eq!(after.len(), 35);
}

/// Подсказка апгрейда на живых данных: заголовок кеглем 14, ценник кеглем
/// 13 БЕЗ строки времени, недостающий ресурс красным, а у недоступного —
/// блок требований через два перевода строки (`:1892-1906`).
#[test]
fn live_upgrade_hint_shape() {
    let Some(mut w) = live_world() else {
        return;
    };
    let atlas = HudAtlasRes::test_with_upgrade_locale(&[("eurmil.1", "Сорта пшеницы")]);
    let one = live_index(&w, "eurmil.1");
    w.set_resources(0, [100_000; sim::class::NUM_RESOURCES]);
    let rich = upgrade_hint(&w, 0, one, &atlas);
    assert_eq!(
        rich,
        format!(
            "%style(serif14)%%color(FFFFFF)%Сорта пшеницы\r\n{BREAKSPACE2}%style(serif13)%\
             %color(FFFFFF)%Еда: %color(FFAA00)%750   %color(FFFFFF)%\
             %color(FFFFFF)%Золото: %color(FFAA00)%250   %color(FFFFFF)%"
        )
    );
    assert!(!rich.contains("Время"), "у апгрейда времени в ценнике нет");
    // Пустой банк красит числа и не добавляет ничего больше: вердикт
    // по-прежнему `ok`, требований у первого уровня нет.
    w.set_resources(0, [0; sim::class::NUM_RESOURCES]);
    let poor = upgrade_hint(&w, 0, one, &atlas);
    assert!(poor.contains("Еда: %color(FF0000)%750"));
    assert!(!poor.contains("Требуются"));
    // Второй уровень: требование — апгрейд XVIII века, значит блок
    // «Требуются улучшения» (miscext2.script:207).
    w.set_resources(0, [100_000; sim::class::NUM_RESOURCES]);
    sim::upgrade::apply(&mut w, None, 0, one);
    let two = live_index(&w, "eurmil.2");
    let gated = upgrade_hint(&w, 0, two, &atlas);
    assert!(
        gated.contains(&format!("{CRLF}{CRLF}%color(FF0000)%")),
        "{gated}"
    );
    assert!(gated.contains("auscen.1"), "имя требования: {gated}");
}

/// Шаблон `tooltiptype` доезжает до подсказки через таблицу эффектов ядра:
/// у `ausbar.pikeman.1.1` в живых данных `tooltiptype = 1`, `value = 1`
/// (country.script:953), у `ausart.cannon.2.1` — `7` и `-2500000`, и
/// последнее печатается делённым на 100000 (country.script:4038-4039).
#[test]
fn live_upgrade_hint_uses_tooltiptype_and_value() {
    let Some(w) = live_world() else {
        return;
    };
    let atlas = HudAtlasRes::test_with_upgrade_locale(&[
        ("tooltiptype.1", "Фехтование (сила удара +%value%)"),
        (
            "tooltiptype.7",
            "Металлообработка (время постройки %value%%)",
        ),
    ]);
    let pike = live_index(&w, "ausbar.pikeman.1.1");
    assert!(
        upgrade_hint(&w, 0, pike, &atlas).contains("Фехтование (сила удара +1)"),
        "{}",
        upgrade_hint(&w, 0, pike, &atlas)
    );
    let cannon = live_index(&w, "ausart.cannon.2.1");
    assert!(
        upgrade_hint(&w, 0, cannon, &atlas).contains("Металлообработка (время постройки -25%)"),
        "{}",
        upgrade_hint(&w, 0, cannon, &atlas)
    );
}

/// Чужая постройка своей сетки апгрейдов не даёт: цену ядро списало бы с
/// её владельца.
#[test]
fn enemy_building_has_no_upgrade_grid() {
    let (mut w, _) = stand(vec![def(0, "ausaca.1", 1, 0, 0)]);
    let enemy = w
        .place_building(1, 0, Map::tile_center(30, 30))
        .expect("чужая академия");
    assert!(slots_of(&w, enemy).is_empty());
}

/// Координаты апгрейдов и производства одной постройки НЕ ПЕРЕСЕКАЮТСЯ ни
/// у одной релизной нации — иначе две иконки легли бы в одну клетку.
#[test]
fn upgrade_cells_never_collide_with_produce() {
    for cid in 0..sim::nation::MAX_COUNTRY_COUNT_RELEASE {
        let n = sim::nation::build(cid);
        for place in &n.upgrade_places {
            let Some(fp) = n.produce_of(&place.building_sid) else {
                continue; // панель без производства
            };
            for sid in &place.upgrades {
                let Some(u) = n.upgrades.iter().find(|u| &u.id == sid) else {
                    continue;
                };
                for ps in &fp.build {
                    assert!(
                        ps.x != u.x || ps.y != u.y,
                        "нация {cid}: {} и {} делят клетку ({},{})",
                        ps.sid,
                        u.id,
                        u.x,
                        u.y
                    );
                }
            }
        }
    }
}
