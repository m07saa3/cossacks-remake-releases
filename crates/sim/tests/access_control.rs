//! Доступность найма и постройки (`sim.access-control`):
//! `_player_CheckAccessControlRequirements` (player.script:326-449),
//! `unitlock` (country.script:3118-3129), лимит артиллерии
//! (unit.script:2441-2445) и отмена остатка очереди при пропаже требования
//! (doprogressorders.inc:280-290).
//!
//! Планка сверки — **data**: числа берутся из оригинала со ссылкой
//! `файл:строка` (пути от `data\` Steam-копии), допуск ноль. Разбор —
//! `docs/spec/population-limit.md` §6, `docs/design/m4-access-control.md`.

use sim::access::{self, Access, Requirement, ARTIND_NONE, NUM_ARTILLERY_TYPES};
use sim::building::{BuildingClass, BuildingId, Footprint};
use sim::class::{UnitClass, NUM_KINDS};
use sim::economy::{RES_FOOD, RES_GOLD, RES_IRON, RES_WOOD};
use sim::production::{self, ProduceEntry, COST_PERCENT_BASE};
use sim::{Command, Fx, Map, World, NUM_RESOURCES, V2};

// ---- строительные леса --------------------------------------------------

fn unit_class(sid: &str, build_ticks: u32, price: [i64; NUM_RESOURCES]) -> UnitClass {
    UnitClass {
        sid: sid.into(),
        maxhp: 100,
        speed: Fx::ONE,
        radius: Fx::ONE / 4,
        protection: [0; NUM_KINDS],
        price,
        weapon: None,
        build_ticks,
        cost_percent: COST_PERCENT_BASE,
        fishing: Default::default(),
        mercenary: false,
        usage: 0,
        aiforce: 0,
        shield: 0,
        material: sim::class::MATERIAL_BODY,
        kmask: sim::class::mmask(sim::class::MATERIAL_BODY),
        unit_lock: 0,
        artind: ARTIND_NONE,
        turn_step: sim::Fx::from_num(11125) / 1000,
        move_turn_step: sim::Fx::from_num(11125) / 1000,
        move_step_interval_ms: 25,
        bcapture: false,
        bartprepare: false,
        shot_cost: [0; sim::NUM_RESOURCES],
        bturnoff: false,
        score: 0,
        weapons: Vec::new(),
        search_min: None,
        vision: 0,
        consume: [0; NUM_RESOURCES],
        nohungry: false,
        bpriest: false,
        sm_interval_ms: 100,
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

/// Здание-леса. `farm` здесь задан НЕ по оригиналу (у порта, артдепо и
/// дипцентра жилья нет — присваивания `objprop.farm` есть только у `cen`,
/// `hou`, `bar`, `ba2`, unit.script:2375-2498): иначе соседний гейт населения
/// (`bFarmOk`, doprogressorders.inc:142) останавливал бы найм на нулевом
/// потолке и тесты доступности проверяли бы не свою механику. Сам лимит
/// населения закрыт `crates/sim/tests/population_limit.rs`.
fn bld(sid: &str) -> BuildingClass {
    let mut c = BuildingClass::simple(sid, 5_000, Footprint::rect(2, 2));
    c.farm = 1_000;
    c
}

fn rich(w: &mut World) {
    w.set_resources(0, [10_000; NUM_RESOURCES]);
}

fn produce(b: BuildingId, class: u16, amount: i32) -> Command {
    Command::Produce {
        buildings: vec![b],
        class,
        amount,
    }
}

fn orders(w: &World, b: BuildingId) -> Vec<(u16, i32, u32)> {
    w.building(b)
        .unwrap()
        .orders
        .iter()
        .map(|o| (o.class, o.amount, o.progress))
        .collect()
}

/// Реальные классы из `extracted/*.ron` с прикреплённым справочником наций.
/// None — экстрактор ещё не гонялся (тест тогда пропускается).
fn real() -> Option<(Vec<UnitClass>, Vec<BuildingClass>)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted");
    let (Ok(udb), Ok(bdb)) = (
        sim::classgen::SpecDb::load(&dir.join("units.ron")),
        sim::classgen::BuildingDb::load(&dir.join("buildings.ron")),
    ) else {
        eprintln!("skip: extracted/*.ron не сгенерированы");
        return None;
    };
    let mut units = sim::classgen::build(&udb);
    let mut buildings = sim::classgen::build_buildings(&bdb);
    sim::classgen::attach_production(&mut buildings, &mut units);
    Some((units, buildings))
}

// ---- данные оригинала (планка data) -------------------------------------

/// Артдепо каждой нации даёт 5/5/10/3 слотов лимита артиллерии
/// (`objprop.artdepo[0..3]`, unit.script:2441-2444; флаг `bartdepo := True` —
/// unit.script:2445). Больше ни одно здание игры лимита не даёт: присваивание
/// `objprop.artdepo` встречается только в блоке `csid+'art'`.
#[test]
fn real_art_depots_give_5_5_10_3() {
    let Some((_, buildings)) = real() else { return };
    let depots: Vec<&BuildingClass> = buildings
        .iter()
        .filter(|b| b.artdepo != [0; NUM_ARTILLERY_TYPES])
        .collect();
    // 23, а не 24: сценарная нация `mis` артдепо не имеет. Её ростер —
    // короткий список `mis*`-объектов (country.script:2612-2637), а блок
    // национальных зданий при `incid = mis` не исполняется вовсе
    // (`if (not mis)`, unit.script:2103), поэтому `misart` — призрак метки,
    // а не объект. Пока ключ справочника был одним sid, призрак попадал в
    // таблицу и давал двадцать четвёртое артдепо (пакет Я1б).
    assert_eq!(
        depots.len(),
        23,
        "артдепо ровно по одному на нацию, кроме mis"
    );
    for d in &depots {
        assert!(d.sid.ends_with("art"), "не артдепо: {}", d.sid);
        assert_eq!(d.artdepo, [5, 5, 10, 3], "{}", d.sid);
    }
}

/// `unitlock` в шиппящейся игре — ровно две записи, одинаковые у всех наций:
/// дипцентр `<csid>dip` = 1 (country.script:3120-3123) и паром `ferry` = 10
/// (country.script:3126-3129). Дипцентр — здание, и он доезжает до продукта;
/// паром — корабль, и с кирпича N-K81 он тоже доезжает до ядра
/// (`classgen::is_core_class` пропускает `media = water`), поэтому проверяются
/// оба (см. docs/design/m4-access-control.md §7 и nk81-naval.md §2).
#[test]
fn real_dipcentre_is_limited_to_one() {
    let Some((units, buildings)) = real() else {
        return;
    };
    let locked: Vec<&BuildingClass> = buildings.iter().filter(|b| b.unit_lock > 0).collect();
    // 23, а не 24: сценарная нация `mis` — короткий набор членов
    // (country.script:2612-2637), секции UNIT LOCK у неё нет вовсе.
    assert_eq!(locked.len(), 23, "лимит есть у дипцентров 23 наций");
    for b in &locked {
        assert!(b.sid.ends_with("dip"), "не дипцентр: {}", b.sid);
        assert_eq!(b.unit_lock, 1, "{}", b.sid);
    }
    // Дипцентра `misdip` в справочнике НЕТ вовсе — и это исправление, а не
    // потеря: `.prop` у него есть, но блок национальных зданий при
    // `incid = mis` не исполняется (`if (not mis)`, unit.script:2103), а в
    // ростере `mis` его нет (country.script:2612-2637). Прежний ключ «один
    // sid» собирал метку `csid+'dip'` конкатенацией и заводил объект-призрак
    // (пакет Я1б, ключ (нация, sid)).
    assert!(sim::classgen::building_index(&buildings, "misdip").is_none());
    // ПАРОМ (кирпич N-K81: водные классы доехали до ядра) — единственный
    // юнит с лимитом, и лимит равен десяти (country.script:3126-3129).
    let locked_units: Vec<&str> = units
        .iter()
        .filter(|c| c.unit_lock > 0)
        .map(|c| c.sid.as_str())
        .collect();
    assert_eq!(locked_units, vec!["ferry"]);
    let fi = sim::classgen::class_index(&units, "ferry").expect("ferry");
    assert_eq!(units[fi as usize].unit_lock, 10);
    // То же число в справочнике наций (country.script:3129).
    let ferry = sim::nation::build(0).lock_of("ferry").cloned().unwrap();
    assert_eq!((ferry.lock_sid.as_str(), ferry.count), ("ferry", 10));
}

/// Требования найма и постройки приезжают из секции FIXED PRODUCE
/// (country.script:2926-3116) через `_country_AddFixedProduceWithAccessControl`
/// (country.script:510-529).
#[test]
fn real_requirements_come_from_nation_scripts() {
    let Some((units, buildings)) = real() else {
        return;
    };
    let bi = |sid: &str| sim::classgen::building_index(&buildings, sid).expect(sid);
    let ci = |sid: &str| sim::classgen::class_index(&units, sid).expect(sid);
    let entry = |b: &str, u: &str| {
        let c = ci(u);
        buildings[bi(b) as usize]
            .produces
            .iter()
            .find(|e| e.class == c)
            .cloned()
            .unwrap_or_else(|| panic!("{b} не нанимает {u}"))
    };

    // Пикинёр в казарме требует кузницу (country.script:3027).
    let pike = entry("ausbar", "pikeman");
    assert_eq!(pike.requirements.len(), 1);
    assert_eq!(pike.requirements[0].buildings, vec![bi("ausbla")]);
    assert!(pike.requirements[0].units.is_empty());
    assert!(pike.requirements[0].upgrades.is_empty());

    // Кирасир в конюшне — кузница И апгрейд XVIII века `<csid>cen.1`
    // (country.script:2982, имя — country.script:2641).
    let cuir = entry("aussta", "cuirassier");
    assert_eq!(cuir.requirements.len(), 2);
    assert_eq!(cuir.requirements[0].buildings, vec![bi("ausbla")]);
    assert_eq!(cuir.requirements[1].upgrades, vec!["auscen.1".to_string()]);

    // Крестьянин в ратуше — без требований (country.script:2956).
    assert!(entry("auscen", "peaaus").requirements.is_empty());

    // Постройки: дом требует ратушу (country.script:2927), сама ратуша — ничего
    // (country.script:2926).
    assert_eq!(
        buildings[bi("aushou") as usize].requirements[0].buildings,
        vec![bi("auscen")]
    );
    assert!(buildings[bi("auscen") as usize].requirements.is_empty());

    // Общее для многих наций здание (`eursto`, country.script:2851) требует
    // ратушу СВОЕЙ нации (country.script:2940). Класс в ядре один, поэтому в
    // требование сложены ратуши всех наций, которые этим складом пользуются.
    let sto = &buildings[bi("eursto") as usize].requirements[0].buildings;
    assert!(sto.contains(&bi("auscen")) && sto.contains(&bi("fracen")));
    assert!(!sto.contains(&bi("ruscen")), "у России свой склад russto");

    // Казарма XVIII в. — требование-апгрейд (country.script:2937), у Шотландии
    // вместо него кузница (country.script:2935).
    assert_eq!(
        buildings[bi("ausba2") as usize].requirements[0].upgrades,
        vec!["auscen.1".to_string()]
    );
    assert_eq!(
        buildings[bi("scoba2") as usize].requirements[0].buildings,
        vec![bi("scobla")]
    );
}

/// Членский флаг нации: Испания общего пикинёра показать может, а нанять —
/// нет (`_country_AddMember('pikeman', not spa, ...)`, country.script:2685),
/// у неё свой `pikemanspa` (country.script:2908).
#[test]
fn real_spain_cannot_hire_the_common_pikeman() {
    let Some((units, buildings)) = real() else {
        return;
    };
    let bi = sim::classgen::building_index(&buildings, "spabar").unwrap();
    let enabled = |sid: &str| {
        let c = sim::classgen::class_index(&units, sid).expect(sid);
        buildings[bi as usize]
            .produces
            .iter()
            .find(|e| e.class == c)
            .map(|e| e.enabled)
    };
    assert_eq!(enabled("pikeman"), Some(false));
    assert_eq!(enabled("pikemanspa"), Some(true));
    // У Австрии тот же общий пикинёр разрешён (country.script:2680).
    let aus = sim::classgen::building_index(&buildings, "ausbar").unwrap();
    let c = sim::classgen::class_index(&units, "pikeman").unwrap();
    assert!(
        buildings[aus as usize]
            .produces
            .iter()
            .find(|e| e.class == c)
            .unwrap()
            .enabled
    );
}

/// Naval-roster. У всех верфей проверяем каждую пару нация × корабль и
/// ячейки из fixedproduce. Состав — country.script:2795–2812, 2894;
/// депо и апгрейды — :2642–2643, 3103–3111, 3503, 3650.
#[test]
fn naval_port_access_matches_each_nation_and_its_requirements() {
    let Some((units, buildings)) = real() else {
        return;
    };
    let ships: Vec<_> = units
        .iter()
        .enumerate()
        .filter(|(_, c)| c.is_water())
        .map(|(i, c)| (i as u16, c.sid.clone()))
        .collect();
    assert_eq!(ships.len(), 9);
    let mut w = World::new(1, Map::open(64, 64), units).with_building_classes(buildings);
    let mut ports = 0;
    for nation in sim::nation::all() {
        let sid = nation.port();
        let Some(roster) = nation.produce_of(&sid) else {
            assert_eq!(sim::nation::sid_by_cid(nation.cid), Some("mis"));
            continue;
        };
        ports += 1;
        let cid = nation.cid;
        let csid = sim::nation::sid_by_cid(cid).unwrap();
        let index =
            |name: &str| sim::classgen::building_index_for(&w.building_classes, cid, name).unwrap();
        let port = index(&sid);
        let depot = index(&format!("{csid}art"));
        w.set_nation(0, cid);
        let id = w
            .place_building_forced(0, port, Map::tile_center(32, 32))
            .unwrap();
        assert_eq!(w.building(id).unwrap().cid, cid);
        let table = w.building_classes[port as usize].production_for(cid);
        for (class, ship) in &ships {
            let slot = roster
                .build
                .iter()
                .find(|e| e.sid == *ship && nation.is_enabled(ship));
            let cell = table.iter().find(|e| e.class == *class && e.enabled);
            assert_eq!(
                cell.map(|e| (e.x, e.y)),
                slot.map(|e| (e.x, e.y)),
                "{csid} {ship}"
            );
            let expected = match slot {
                None => Access::NotEnabled,
                Some(_) if ship == "fishboat" => Access::Ok,
                Some(_) => Access::NoPrerequisite,
            };
            assert_eq!(
                access::produce_access(&w, id, *class),
                expected,
                "{csid} {ship}"
            );
        }
        let art = w
            .place_building_forced(0, depot, Map::tile_center(12, 12))
            .unwrap();
        for (class, ship) in &ships {
            let expected = if !nation.is_enabled(ship) {
                Access::NotEnabled
            } else if matches!(ship.as_str(), "frigate" | "xebec" | "battleship") {
                Access::NoPrerequisite
            } else {
                Access::Ok
            };
            assert_eq!(
                access::produce_access(&w, id, *class),
                expected,
                "{csid} {ship}"
            );
        }
        w.set_upgrade_done(0, &format!("{csid}aca.6"));
        w.set_upgrade_done(0, &format!("{csid}aca.29"));
        for (class, ship) in &ships {
            let expected = if nation.is_enabled(ship) {
                Access::Ok
            } else {
                Access::NotEnabled
            };
            assert_eq!(
                access::produce_access(&w, id, *class),
                expected,
                "{csid} {ship}"
            );
        }
        w.demolish_building(id);
        w.demolish_building(art);
    }
    assert_eq!(ports, sim::nation::NUM_COUNTRIES - 1);
}

/// Одна модель `turpor` (country.script:2646–2652, 2854–2859).
/// Яхта только у Турции (:2805–2807), шебека есть у обеих (:2810).
/// Захват недостроя (building.inc/nothing.inc:298–304) меняет владельца,
/// но сохраняет cid (miscext.script:916–920, 973–974).
fn naval_ports() -> (World, BuildingId, BuildingId) {
    let mut fish = unit_class("fishboat", 2, [0; NUM_RESOURCES]);
    // unit.script:1862, 1867. Время найма сокращено для теста.
    fish.price[RES_WOOD as usize] = 600;
    fish.cost_percent = 10_500;
    fish.usage = sim::naval::USAGE_FISHER;
    let mut ships = vec![
        unit_class("ferry", 2, [1; NUM_RESOURCES]),
        fish,
        unit_class("pikeman", 1, [0; NUM_RESOURCES]),
        unit_class("xebec", 2, [0; NUM_RESOURCES]),
        unit_class("yachttur", 2, [1; NUM_RESOURCES]),
    ];
    for ship in ships.iter_mut().filter(|s| s.sid != "pikeman") {
        ship.media = sim::class::MEDIA_WATER;
    }
    let mut port = bld("turpor");
    port.usage = sim::building::USAGE_PORT;
    let mut buildings = vec![bld("algart"), bld("turart"), port];
    sim::classgen::attach_production(&mut buildings, &mut ships);
    let mut map = Map::open(64, 64);
    for z in 80..128 {
        for x in 0..128 {
            map.set_tag_both(x, z, sim::map::TAG_WATER);
        }
    }
    let mut w = World::new(1, map, ships).with_building_classes(buildings);
    let tur = sim::nation::cid_by_sid("tur").unwrap();
    let alg = sim::nation::cid_by_sid("alg").unwrap();
    w.set_nation(0, alg);
    w.set_nation(1, tur);
    rich(&mut w);
    let local = w
        .place_building_forced(0, 2, Map::tile_center(12, 32))
        .unwrap();
    w.place_building_forced(0, 0, Map::tile_center(12, 12))
        .unwrap();
    let captured = w.place_foundation(1, 2, Map::tile_center(32, 32)).unwrap();
    let guard = sim::classgen::class_index(&w.classes, "pikeman").unwrap();
    w.spawn(0, guard, Map::tile_center(35, 32));
    w.buildings[captured.index as usize].capture_timer = 1;
    w.step(&[]);
    let b = w.building(captured).unwrap();
    assert_eq!((b.owner, b.cid), (0, tur));
    w.buildings[captured.index as usize].hp = w.building_classes[2].maxhp;
    w.step(&[]);
    assert!(w.building(captured).unwrap().built);
    (w, local, captured)
}

#[test]
fn naval_capture_keeps_the_building_nation_and_charges_the_new_owner() {
    let (mut w, local, captured) = naval_ports();
    let xebec = sim::classgen::class_index(&w.classes, "xebec").unwrap();
    let yacht = sim::classgen::class_index(&w.classes, "yachttur").unwrap();
    w.set_upgrade_done(0, "algaca.6");
    assert_eq!(access::produce_access(&w, local, xebec), Access::Ok);
    assert_eq!(access::produce_access(&w, local, yacht), Access::NotEnabled);
    let bank = w.resources(0);
    w.step(&[produce(local, yacht, 1)]);
    assert!(orders(&w, local).is_empty());
    assert_eq!(w.resources(0), bank);
    let mut w = sim::snapshot::load(&sim::snapshot::save(&w).unwrap()).unwrap();
    assert_eq!(
        access::produce_access(&w, captured, yacht),
        Access::NoPrerequisite
    );
    w.step(&[produce(captured, yacht, 1)]);
    assert!(orders(&w, captured).is_empty());
    w.place_building_forced(0, 1, Map::tile_center(32, 12))
        .unwrap();
    assert_eq!(
        access::produce_access(&w, captured, xebec),
        Access::NoPrerequisite
    );
    w.set_upgrade_done(0, "turaca.6");
    assert_eq!(access::produce_access(&w, captured, xebec), Access::Ok);
    assert_eq!(access::produce_access(&w, captured, yacht), Access::Ok);
    let point =
        sim::naval::port_resource_point(&w.map, w.building(captured).unwrap().pos()).unwrap();
    w.step(&[Command::Produce {
        buildings: vec![local, captured],
        class: yacht,
        amount: 1,
    }]);
    assert!(orders(&w, local).is_empty());
    assert_eq!(orders(&w, captured), [(yacht, 1, 1)]);
    assert_eq!(w.resources(0), bank.map(|v| v - 1));
    assert_eq!(w.resources(1), [0; NUM_RESOURCES]);
    w.step(&[]);
    assert!(orders(&w, captured).is_empty());
    let yacht = w
        .units
        .iter()
        .find(|u| u.alive && u.class == yacht)
        .unwrap();
    assert_eq!(
        (yacht.owner, yacht.cid, yacht.pos),
        (0, w.building(captured).unwrap().cid, point)
    );
}

fn ships_from(w: &World, port: BuildingId, class: u16) -> Vec<sim::world::UnitId> {
    let b = w.building(port).unwrap();
    w.units
        .iter()
        .enumerate()
        .filter(|(_, u)| u.alive && u.owner == b.owner && u.cid == b.cid && u.class == class)
        .map(|(index, u)| sim::world::UnitId {
            index: index as u32,
            generation: u.generation,
        })
        .collect()
}

#[test]
fn naval_ferry_limits_are_independent_after_capture_and_snapshot() {
    let (mut w, local, captured) = naval_ports();
    w.place_building_forced(0, 1, Map::tile_center(32, 12))
        .unwrap();
    let ferry = sim::classgen::class_index(&w.classes, "ferry").unwrap();
    // country.script:3126–3129, player.script:368–371.
    assert_eq!(w.classes[ferry as usize].unit_lock, 10);
    for port in [local, captured] {
        assert_eq!(access::produce_access(&w, port, ferry), Access::Ok);
        // Снимаем приказ движения, чтобы корабли не задерживали очередной
        // спуск у стапеля (doprogressorders.inc:33–43).
        w.step(&[produce(port, ferry, 10)]);
        for _ in 0..40 {
            let units = ships_from(&w, port, ferry);
            if units.len() == 10 {
                break;
            }
            w.step(&[Command::Stop { units }]);
        }
        assert_eq!(ships_from(&w, port, ferry).len(), 10);
        assert_eq!(access::produce_access(&w, port, ferry), Access::LockCount);
        let bank = w.resources(0);
        w.step(&[produce(port, ferry, 1)]);
        assert!(orders(&w, port).is_empty());
        assert_eq!(w.resources(0), bank);
        let mut restored = sim::snapshot::load(&sim::snapshot::save(&w).unwrap()).unwrap();
        assert_eq!(
            sim::snapshot::state_hash(&restored),
            sim::snapshot::state_hash(&w)
        );
        for id in [local, captured] {
            assert_eq!(
                access::produce_access(&restored, id, ferry),
                access::produce_access(&w, id, ferry)
            );
        }
        restored.ensure_counts_for_test();
        assert_eq!(
            access::produce_access(&restored, port, ferry),
            Access::LockCount
        );
        restored.check_derived_caches().unwrap();
        w = restored;
    }
    w.kill(ships_from(&w, local, ferry)[0]);
    assert_eq!(access::produce_access(&w, local, ferry), Access::Ok);
    assert_eq!(
        access::produce_access(&w, captured, ferry),
        Access::LockCount
    );
    w.check_derived_caches().unwrap();
}

#[test]
fn naval_fishboat_price_and_refund_use_the_producing_port_nation() {
    let (mut w, local, captured) = naval_ports();
    let fish = sim::classgen::class_index(&w.classes, "fishboat").unwrap();
    let wood = RES_WOOD as usize;
    let price =
        |w: &World, port| production::unit_cost_at(w, w.building(port).unwrap(), fish)[wood];
    // unit.script:5658, 6002, 6051. Две местные лодки, одна с захваченной верфи.
    w.step(&[produce(local, fish, 2), produce(captured, fish, 1)]);
    for _ in 1..4 {
        w.step(&[]);
    }
    assert_eq!(w.resources(0)[wood], 10_000 - 3 * 600);
    assert_eq!((price(&w, local), price(&w, captured)), (661, 630));
    let mut bank = w.resources(0);
    bank[wood] = 630;
    w.set_resources(0, bank);
    assert!(!production::can_afford_at(
        &w,
        w.building(local).unwrap(),
        fish
    ));
    assert!(production::can_afford_at(
        &w,
        w.building(captured).unwrap(),
        fish
    ));
    w.step(&[produce(local, fish, 1), produce(captured, fish, 1)]);
    assert!(orders(&w, local).is_empty());
    assert_eq!(w.resources(0)[wood], 0);
    assert_eq!(w.building(captured).unwrap().orders[0].restype, 1);
    let mut w = sim::snapshot::load(&sim::snapshot::save(&w).unwrap()).unwrap();
    assert_eq!((price(&w, local), price(&w, captured)), (661, 630));
    w.kill(ships_from(&w, captured, fish)[0]);
    assert_eq!((price(&w, local), price(&w, captured)), (661, 600));
    // При отмене берётся сохранённый restype (unit.script:5937–5967).
    w.step(&[Command::CancelProduce {
        buildings: vec![captured],
        class: fish,
        amount: 1,
    }]);
    assert_eq!(w.pending_resources(0)[wood], 630);
    w.step(&[]);
    assert_eq!(w.resources(0)[wood], 630);
    w.step(&[produce(captured, fish, production::INFINITE)]);
    assert_eq!(w.pending_resources(0)[wood], 30);
    w.check_derived_caches().unwrap();
}

// ---- unitlock -----------------------------------------------------------

/// Паром: `unitlock = 10` (country.script:3129). Считается `counter.all`, и
/// иконка в панели при достижении лимита ИСЧЕЗАЕТ (showunitcontrol.inc:1214),
/// то есть заказать нельзя; уже стоящая очередь доигрывает ТЕКУЩУЮ единицу и
/// отменяется с возвратом (doprogressorders.inc:280-290).
#[test]
fn unit_lock_blocks_the_order_and_cancels_the_queue_with_refund() {
    let mut ferry = unit_class("ferry", 2, [0, 0, 0, 10, 0, 0]);
    ferry.unit_lock = 10; // country.script:3129
    let mut port = bld("eurpor");
    port.produces = vec![ProduceEntry::new(0, 2, 0)];
    let mut w = World::new(1, Map::open(64, 64), vec![ferry]).with_building_classes(vec![port]);
    rich(&mut w);
    let p = w.place_building(0, 0, Map::tile_center(8, 8)).unwrap();

    // Семь паромов уже есть — заказ проходит.
    for i in 0..7 {
        w.spawn(0, 0, Map::tile_center(20 + i, 20));
    }
    let before = w.resources(0);
    w.step(&[produce(p, 0, 5)]);
    assert_eq!(orders(&w, p), vec![(0, 5, 1)]);
    assert_eq!(
        before[RES_GOLD as usize] - w.resources(0)[RES_GOLD as usize],
        50
    );

    // Выпущены четыре: перед рождением четвёртого счётчик уже 10, поэтому
    // остаток (одна штука) отменяется с возвратом, а сам четвёртый рождается —
    // одиннадцатый паром существует, как и в оригинале.
    for _ in 0..20 {
        w.step(&[]);
    }
    assert_eq!(w.alive_by_owner(0), 11);
    assert!(orders(&w, p).is_empty(), "остаток очереди снят");
    assert_eq!(
        before[RES_GOLD as usize] - w.resources(0)[RES_GOLD as usize],
        40,
        "возврат за неотработанную единицу"
    );

    // Новый заказ теперь отклоняется целиком: ни слота, ни списания.
    let after = w.resources(0);
    w.step(&[produce(p, 0, 3)]);
    assert!(orders(&w, p).is_empty());
    assert_eq!(w.resources(0), after);
    assert_eq!(access::produce_access(&w, p, 0), Access::LockCount);
}

/// Дипцентр: `unitlock = 1` (country.script:3123), и счётчик — `counter.all`,
/// то есть ФУНДАМЕНТ уже занимает лимит (unit.script:3844,
/// building.inc/initial.inc:194). Снос фундамента лимит освобождает
/// (unit.script:3969).
#[test]
fn building_unit_lock_counts_foundations() {
    let mut dip = bld("ausdip");
    dip.unit_lock = 1; // country.script:3123
    dip.buildtime = 100;
    let mut w = World::new(1, Map::open(64, 64), vec![unit_class("pea", 10, [0; 6])])
        .with_building_classes(vec![dip]);
    rich(&mut w);
    let construct = |x: i32| Command::Construct {
        owner: 0,
        class: 0,
        pos: Map::tile_center(x, 8),
        builders: Vec::new(),
    };
    w.step(&[construct(8)]);
    assert_eq!(w.buildings_alive(), 1);
    assert!(!w.buildings[0].built, "заложен фундамент");
    // Второй дипцентр не закладывается: недостроенный уже занял лимит.
    w.step(&[construct(20)]);
    assert_eq!(w.buildings_alive(), 1);
    assert_eq!(access::construct_access(&w, 0, 0), Access::LockCount);

    let id = BuildingId {
        index: 0,
        generation: 0,
    };
    w.demolish_building(id);
    assert_eq!(access::construct_access(&w, 0, 0), Access::Ok);
    w.step(&[construct(20)]);
    assert_eq!(w.buildings_alive(), 1);
}

// ---- лимит артиллерии ---------------------------------------------------

/// Лимит артиллерии набирается из ДОСТРОЕННЫХ артдепо
/// (`artlimit[i] += artdepo[i]`, unit.script:3826-3830): 5/5/10/3 за штуку
/// (unit.script:2441-2444). Сверх лимита заказ НЕ принимается: обработчик
/// клика требует строго `ok` (eventunitcontrol.inc:531-532), хотя иконка при
/// `artlimit` не исчезает, а лишь затемняется (showunitcontrol.inc:1385-1390).
#[test]
fn artillery_limit_comes_from_depots_and_blocks_the_order() {
    let mut cannon = unit_class("cannon", 3, [0, 0, 0, 400, 0, 0]);
    cannon.artind = 0; // gc_obj_artind_cannon (dmscript.global:450)
    let mut depot = bld("ausart");
    depot.artdepo = [5, 5, 10, 3]; // unit.script:2441-2444
    depot.produces = vec![ProduceEntry::new(0, 0, 0)];
    let mut w = World::new(1, Map::open(96, 96), vec![cannon]).with_building_classes(vec![depot]);
    rich(&mut w);
    let a = w.place_building(0, 0, Map::tile_center(8, 8)).unwrap();
    assert_eq!(
        [0, 1, 2, 3].map(|i| access::art_limit(&w, 0, i)),
        [5, 5, 10, 3]
    );
    // Второе артдепо удваивает все четыре лимита; снос возвращает как было.
    let b = w.place_building(0, 0, Map::tile_center(20, 8)).unwrap();
    assert_eq!(
        [0, 1, 2, 3].map(|i| access::art_limit(&w, 0, i)),
        [10, 10, 20, 6]
    );
    w.demolish_building(b);
    // Фундамент лимита не даёт: складывается только при достройке
    // (unit.script:3800, 3826-3830). Место берётся СВОБОДНОЕ: на клетках
    // снесённого депо ещё лежит руина (N-R1-d, `sim::ruins`).
    w.place_foundation(0, 0, Map::tile_center(32, 8)).unwrap();
    assert_eq!(access::art_limit(&w, 0, 0), 5);

    // Пять пушек — лимит выбран.
    for i in 0..5 {
        w.spawn(0, 0, Map::tile_center(40 + i, 40));
    }
    assert_eq!(access::art_count(&w, 0, 0), 5);
    assert_eq!(access::produce_access(&w, a, 0), Access::ArtLimit);

    // Заказ отклонён целиком: ни слота, ни списания.
    let before = w.resources(0);
    w.step(&[produce(a, 0, 1)]);
    assert!(orders(&w, a).is_empty());
    assert_eq!(w.resources(0), before);

    // Одна пушка погибла — гейт открылся, заказ принимается.
    let victim = w.units.iter().position(|u| u.alive).unwrap();
    w.kill(sim::UnitId {
        index: victim as u32,
        generation: w.units[victim].generation,
    });
    assert_eq!(access::produce_access(&w, a, 0), Access::Ok);
    w.step(&[produce(a, 0, 1)]);
    assert_eq!(orders(&w, a), vec![(0, 1, 1)]);
    assert_eq!(
        before[RES_GOLD as usize] - w.resources(0)[RES_GOLD as usize],
        400
    );
    for _ in 0..2 {
        w.step(&[]);
    }
    assert_eq!(w.alive_by_owner(0), 5, "родилась замена");
}

/// Настоящий смысл гейта `bArtOk` (doprogressorders.inc:154-169, 205): лимит,
/// упавший УЖЕ ПОСЛЕ постановки заказа. Два способа его уронить —
/// пакетный заказ, сам выбирающий лимит рождёнными пушками, и снос артдепо
/// (`artlimit -= artdepo[i]`, unit.script:3930-3934). Оба дают одно и то же:
/// прогресс не идёт ВООБЩЕ, а списанные вперёд ресурсы НЕ возвращаются
/// (`doprogressorders.inc:205`, спека unit-production.md §7).
///
/// Отмены остатка (`:281-290`) артиллерия при этом не вызывает никогда:
/// `bArtOk` охраняет тот же блок, внутри которого стоит проверка на
/// завершении единицы, поэтому до неё дело не доходит — см.
/// docs/design/m4-access-control.md §4.2.
#[test]
fn artillery_limit_falling_after_the_order_stops_the_queue() {
    let mut cannon = unit_class("cannon", 3, [0, 0, 0, 400, 0, 0]);
    cannon.artind = 0;
    let mut depot = bld("ausart");
    depot.artdepo = [5, 5, 10, 3];
    depot.produces = vec![ProduceEntry::new(0, 0, 0)];
    let mut w = World::new(1, Map::open(96, 96), vec![cannon]).with_building_classes(vec![depot]);
    rich(&mut w);
    let a = w.place_building(0, 0, Map::tile_center(8, 8)).unwrap();
    // Четыре пушки уже есть — при лимите 5 свободен ровно один слот.
    for i in 0..4 {
        w.spawn(0, 0, Map::tile_center(40 + i, 40));
    }
    assert_eq!(access::produce_access(&w, a, 0), Access::Ok);

    // Пакет из пяти: в момент заказа лимит ещё жив, платим за все пять вперёд.
    let before = w.resources(0);
    w.step(&[produce(a, 0, 5)]);
    assert_eq!(
        before[RES_GOLD as usize] - w.resources(0)[RES_GOLD as usize],
        2000
    );

    // Первая пушка дозревает: на проверке завершения счётчик ещё 4 из 5, так
    // что остаток НЕ снимается, а пушка рождается пятой и сама выбирает лимит.
    for _ in 0..2 {
        w.step(&[]);
    }
    assert_eq!(w.alive_by_owner(0), 5);
    assert_eq!(orders(&w, a), vec![(0, 4, 0)], "остаток очереди на месте");

    // Дальше очередь стоит сколь угодно долго, и деньги за неё не возвращаются.
    let stalled = w.resources(0);
    for _ in 0..50 {
        w.step(&[]);
    }
    assert_eq!(orders(&w, a), vec![(0, 4, 0)], "прогресс не идёт ВООБЩЕ");
    assert_eq!(w.resources(0), stalled, "возврата за простой нет");
    assert_eq!(w.alive_by_owner(0), 5);

    // Второе артдепо поднимает лимит до 10 — производство продолжается с нуля.
    let b = w.place_building(0, 0, Map::tile_center(20, 8)).unwrap();
    assert_eq!(access::art_limit(&w, 0, 0), 10);
    for _ in 0..3 {
        w.step(&[]);
    }
    assert_eq!(w.alive_by_owner(0), 6);
    assert_eq!(orders(&w, a), vec![(0, 3, 0)]);

    // Снос артдепо роняет лимит под уже поставленный заказ — тот же гейт.
    w.demolish_building(b);
    assert_eq!(access::art_limit(&w, 0, 0), 5);
    let stalled = w.resources(0);
    for _ in 0..50 {
        w.step(&[]);
    }
    assert_eq!(orders(&w, a), vec![(0, 3, 0)]);
    assert_eq!(w.resources(0), stalled);
    assert_eq!(w.alive_by_owner(0), 6);
}

/// Рамная пушка Шотландии делит слот с многостволкой: у обеих `artind = 3`
/// (unit.script:1820, 1852) — это не опечатка спеки, а данные оригинала.
#[test]
fn framegun_shares_the_multicannon_slot() {
    let mut multi = unit_class("multicannon", 3, [0; 6]);
    multi.artind = 3;
    let mut frame = unit_class("framegun", 3, [0; 6]);
    frame.artind = 3;
    let mut depot = bld("scoart");
    depot.artdepo = [5, 5, 10, 3];
    depot.produces = vec![ProduceEntry::new(0, 4, 0), ProduceEntry::new(1, 4, 0)];
    let mut w =
        World::new(1, Map::open(64, 64), vec![multi, frame]).with_building_classes(vec![depot]);
    rich(&mut w);
    let a = w.place_building(0, 0, Map::tile_center(8, 8)).unwrap();
    // Две многостволки и одна рамная выбирают общий лимит 3.
    w.spawn(0, 0, Map::tile_center(20, 20));
    w.spawn(0, 0, Map::tile_center(21, 20));
    assert_eq!(access::art_count(&w, 0, 3), 2);
    w.spawn(0, 1, Map::tile_center(22, 20));
    assert_eq!(access::art_count(&w, 0, 3), 3);
    assert_eq!(access::produce_access(&w, a, 0), Access::ArtLimit);
    assert_eq!(access::produce_access(&w, a, 1), Access::ArtLimit);
    // Заказ по общему слоту не принимается ни на ту, ни на другую
    // (eventunitcontrol.inc:531-532).
    let before = w.resources(0);
    w.step(&[produce(a, 0, 1), produce(a, 1, 1)]);
    assert!(orders(&w, a).is_empty());
    assert_eq!(w.resources(0), before);
}

// ---- требования ---------------------------------------------------------

/// Требование-здание: нужен ДОСТРОЕННЫЙ экземпляр
/// (`counter.built[cid][reqid] > 0`, player.script:396) — фундамент не годится.
#[test]
fn requirement_needs_a_finished_building() {
    let (mut w, bar, _) = smithy_world();
    // Кузницы нет — заказ отклоняется целиком.
    let before = w.resources(0);
    w.step(&[produce(bar, 0, 1)]);
    assert!(orders(&w, bar).is_empty());
    assert_eq!(w.resources(0), before);
    assert_eq!(access::produce_access(&w, bar, 0), Access::NoPrerequisite);

    // Фундамент кузницы требование не закрывает.
    w.place_foundation(0, 1, Map::tile_center(20, 8)).unwrap();
    assert_eq!(access::produce_access(&w, bar, 0), Access::NoPrerequisite);

    // Достроенная — закрывает.
    w.place_building(0, 1, Map::tile_center(32, 8)).unwrap();
    assert_eq!(access::produce_access(&w, bar, 0), Access::Ok);
    w.step(&[produce(bar, 0, 1)]);
    assert_eq!(orders(&w, bar), vec![(0, 1, 1)]);
}

/// Требование пропало во время производства (снесли кузницу): остаток очереди
/// отменяется С ВОЗВРАТОМ, но только после выпуска ТЕКУЩЕЙ единицы
/// (doprogressorders.inc:280-290).
#[test]
fn requirement_lost_mid_queue_cancels_the_remainder_with_refund() {
    let (mut w, bar, smithy) = smithy_world();
    let forge = w.place_building(0, 1, Map::tile_center(32, 8)).unwrap();
    assert_eq!(smithy, 1);
    let before = w.resources(0);
    w.step(&[produce(bar, 0, 3)]);
    // 3 × (25 еды, 3 золота, 20 железа) — цена m1-пикинёра (unit.script:633).
    assert_eq!(
        before[RES_FOOD as usize] - w.resources(0)[RES_FOOD as usize],
        75
    );

    // Кузницу сносят на середине первой единицы.
    for _ in 0..40 {
        w.step(&[]);
    }
    w.demolish_building(forge);
    // Текущая единица доигрывает до конца — прогресс гейтом не тронут.
    for _ in 0..48 {
        w.step(&[]);
    }
    assert_eq!(w.alive_by_owner(0), 0, "89 тиков из 90 мало");
    w.step(&[]);
    assert_eq!(w.alive_by_owner(0), 1, "текущая единица выпущена");
    assert!(orders(&w, bar).is_empty(), "остаток отменён");
    // Возврат — это приход, а приход ложится в накопитель `setres` и доезжает
    // до тратимой казны на ближайшем `WriteRes`, то есть за ≤ 2 тика
    // (`writeres.inc:87-91`, `sim::treasury`).
    w.step(&[]);
    w.step(&[]);
    assert_eq!(
        [RES_FOOD, RES_GOLD, RES_IRON].map(|r| before[r as usize] - w.resources(0)[r as usize]),
        [25, 3, 20],
        "возврат за две неотработанные единицы"
    );
}

/// Требование-апгрейд читается из хранилища выполненных апгрейдов игрока
/// (`upgstate[cid][ind].done`, player.script:427). Самой системы апгрейдов в
/// ядре ещё нет — задача `sim.upgrades`; здесь проверяется стык.
#[test]
fn upgrade_requirement_reads_the_player_upgrade_store() {
    let pike = unit_class("pikeman", 4, [0, 0, 0, 5, 0, 0]);
    let mut bar = bld("ausba2");
    bar.produces = vec![ProduceEntry {
        class: 0,
        x: 0,
        y: 0,
        enabled: true,
        // `century18 = csid+'cen.1'` (country.script:2641).
        requirements: vec![Requirement::upgrade("auscen.1")],
    }];
    let mut w = World::new(1, Map::open(64, 64), vec![pike]).with_building_classes(vec![bar]);
    rich(&mut w);
    let b = w.place_building(0, 0, Map::tile_center(8, 8)).unwrap();

    assert_eq!(access::produce_access(&w, b, 0), Access::NoPrerequisite);
    assert!(w.set_upgrade_done(0, "auscen.1"));
    assert!(
        !w.set_upgrade_done(0, "auscen.1"),
        "второй раз не добавляется"
    );
    assert_eq!(w.upgrades(0), ["auscen.1"]);
    // Апгрейд принадлежит игроку, а не миру: соседу он не помогает.
    assert!(!w.has_upgrade(1, "auscen.1"));
    assert_eq!(access::produce_access(&w, b, 0), Access::Ok);

    // Заказ пошёл; апгрейд отобрали — остаток снят после текущей единицы.
    let before = w.resources(0);
    w.step(&[produce(b, 0, 4)]);
    assert_eq!(
        before[RES_GOLD as usize] - w.resources(0)[RES_GOLD as usize],
        20
    );
    assert!(w.clear_upgrade(0, "auscen.1"));
    for _ in 0..3 {
        w.step(&[]);
    }
    assert_eq!(w.alive_by_owner(0), 1);
    assert!(orders(&w, b).is_empty());
    // Возврат — это приход, а приход ложится в накопитель `setres` и доезжает
    // до тратимой казны на ближайшем `WriteRes`, то есть за ≤ 2 тика
    // (`writeres.inc:87-91`, `sim::treasury`).
    w.step(&[]);
    w.step(&[]);
    assert_eq!(
        before[RES_GOLD as usize] - w.resources(0)[RES_GOLD as usize],
        5
    );
}

/// Объект, не разрешённый нации (`enabled = False`, country.script:332-333),
/// не нанимается: `notenabled` (player.script:349, 448).
#[test]
fn disabled_member_cannot_be_hired() {
    let mut bar = bld("spabar");
    bar.produces = vec![
        ProduceEntry {
            class: 0,
            x: 0,
            y: 0,
            enabled: false,
            requirements: Vec::new(),
        },
        ProduceEntry::new(1, 0, 0),
    ];
    let mut w = World::new(
        1,
        Map::open(64, 64),
        vec![
            unit_class("pikeman", 4, [0, 0, 0, 5, 0, 0]),
            unit_class("pikemanspa", 4, [0, 0, 0, 5, 0, 0]),
        ],
    )
    .with_building_classes(vec![bar]);
    rich(&mut w);
    let b = w.place_building(0, 0, Map::tile_center(8, 8)).unwrap();
    let before = w.resources(0);
    w.step(&[produce(b, 0, 1)]);
    assert!(orders(&w, b).is_empty());
    assert_eq!(w.resources(0), before);
    assert_eq!(access::produce_access(&w, b, 0), Access::NotEnabled);
    // Свой пикинёр нанимается.
    w.step(&[produce(b, 1, 1)]);
    assert_eq!(orders(&w, b), vec![(1, 1, 1)]);
}

/// Постройка тоже проходит проверку доступности — серверная ветка приёма
/// приказа «строить» (readconstruct.inc:34, 54-56): дом без ратуши не
/// закладывается (country.script:2927).
#[test]
fn construct_requires_its_prerequisite_building() {
    let mut house = bld("aushou");
    house.buildtime = 100;
    house.requirements = vec![Requirement::building(1)];
    let mut hall = bld("auscen");
    hall.buildtime = 150;
    let mut w = World::new(1, Map::open(64, 64), vec![unit_class("pea", 10, [0; 6])])
        .with_building_classes(vec![house, hall]);
    rich(&mut w);
    let house_at = |x: i32| Command::Construct {
        owner: 0,
        class: 0,
        pos: Map::tile_center(x, 8),
        builders: Vec::new(),
    };
    w.step(&[house_at(8)]);
    assert_eq!(w.buildings_alive(), 0, "без ратуши дом не закладывается");
    assert_eq!(access::construct_access(&w, 0, 0), Access::NoPrerequisite);

    w.place_building(0, 1, Map::tile_center(30, 30)).unwrap();
    assert_eq!(access::construct_access(&w, 0, 0), Access::Ok);
    w.step(&[house_at(8)]);
    assert_eq!(w.buildings_alive(), 2);
}

/// Требование без единой альтернативы считается ВЫПОЛНЕННЫМ — ветка
/// `if (reqid>0)` оригинала (player.script:394-398): требование, чей объект
/// не нашёлся, не проверяется.
#[test]
fn empty_requirement_is_satisfied() {
    let w = World::new(1, Map::open(8, 8), Vec::new());
    assert!(Requirement::default().met(&w, 0));
    assert!(Requirement::default().is_empty());
    // Коды результата — dmscript.global:1008-1013.
    assert_eq!(
        [
            Access::Ok,
            Access::LockCount,
            Access::ArtLimit,
            Access::NoPrerequisite,
            Access::NotEnabled
        ]
        .map(|a| a.code()),
        [0, 1, 2, 3, 4]
    );
    // Заказ идёт только при `ok` — обработчик клика по иконке
    // (eventunitcontrol.inc:531-532). Затемнение иконки при `artlimit` и
    // `noprerequisit` (showunitcontrol.inc:1385-1390) — косметика.
    assert!(Access::Ok.allows_order());
    for a in [
        Access::LockCount,
        Access::ArtLimit,
        Access::NoPrerequisite,
        Access::NotEnabled,
    ] {
        assert!(!a.allows_order(), "{a:?}");
    }
}

// ---- состояние ----------------------------------------------------------

/// Выполненные апгрейды — часть состояния мира: снапшот и state-hash.
#[test]
fn upgrades_are_part_of_snapshot_and_state_hash() {
    let mut w = World::new(1, Map::open(16, 16), vec![unit_class("pea", 10, [0; 6])]);
    let empty = sim::snapshot::state_hash(&w);
    w.set_upgrade_done(0, "auscen.1");
    let one = sim::snapshot::state_hash(&w);
    assert_ne!(one, empty);
    // Владелец различает состояния: тот же sid у другого игрока — другой хеш.
    let mut other = World::new(1, Map::open(16, 16), vec![unit_class("pea", 10, [0; 6])]);
    other.set_upgrade_done(1, "auscen.1");
    assert_ne!(sim::snapshot::state_hash(&other), one);

    let bytes = sim::snapshot::save(&w).unwrap();
    let restored = sim::snapshot::load(&bytes).unwrap();
    assert_eq!(sim::snapshot::state_hash(&restored), one);
    assert_eq!(restored.upgrades(0), ["auscen.1"]);

    // Порядок хранения — возрастающий, независимо от порядка добавления.
    w.set_upgrade_done(0, "ausaca.6");
    w.set_upgrade_done(0, "ausbla.2");
    assert_eq!(w.upgrades(0), ["ausaca.6", "ausbla.2", "auscen.1"]);
}

// ---- общие леса ---------------------------------------------------------

/// Казарма (класс здания 0), которая нанимает m1-пикинёра (класс 0) при
/// наличии кузницы (класс здания 1) — `country.script:3027`.
fn smithy_world() -> (World, BuildingId, u16) {
    let classes = sim::scenario::m1_classes();
    let mut bar = BuildingClass::simple("ausbar", 2_000, Footprint::rect(4, 4));
    bar.exit_point = V2::ZERO;
    // Казармы дают 150 жилых мест (unit.script:2473) — иначе найм упрётся в
    // гейт населения (doprogressorders.inc:142), а тест не про него.
    bar.farm = 150;
    bar.produces = vec![ProduceEntry {
        class: 0,
        x: 0,
        y: 0,
        enabled: true,
        requirements: vec![Requirement::building(1)],
    }];
    let smithy = BuildingClass::simple("ausbla", 5_500, Footprint::rect(4, 4));
    let mut w = World::new(1, Map::open(64, 64), classes).with_building_classes(vec![bar, smithy]);
    rich(&mut w);
    let b = w.place_building(0, 0, Map::tile_center(8, 8)).unwrap();
    (w, b, 1)
}
