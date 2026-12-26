//! Интеграционный тест на реальных скриптах игры.
//! На машинах без Cossacks 3 (например, GitHub CI) тест ПРОПУСКАЕТСЯ
//! с сообщением — папка игры не является условием зелёного гейта.
//!
//! Планка сверки — **data**: каждое число снабжено ссылкой `unit.script:строка`
//! (путь от `data\scripts\lib\` Steam-копии), допуск ноль.

use data::{SpecDb, UnitSpec};
use std::path::Path;

const GAME: &str = r"D:\SteamLibrary\steamapps\common\Cossacks 3";

fn game() -> Option<&'static Path> {
    let game = Path::new(GAME);
    if game.join("data/scripts/lib/unit.script").is_file() {
        return Some(game);
    }
    eprintln!("ПРОПУСК: папка игры не найдена ({GAME}) — тест на реальных данных не выполняется");
    None
}

#[test]
fn extracts_real_unit_script() {
    let Some(game) = game() else { return };

    let db = spec_extractor::extract_game(game).expect("извлечение из реального unit.script");

    // мастер-case покрывает всю армию: юнитов должно быть много
    assert!(
        db.units.len() > 100,
        "ожидалось >100 sid, извлечено {}",
        db.units.len()
    );

    // эталон: пикинёр (базовая ветка, unit.script:631-640)
    let p = db.units.get("pikeman").expect("pikeman найден");
    assert_eq!(p.maxhp, 90);
    assert_eq!(p.price, vec![25, 0, 0, 3, 20, 0]);
    assert!(
        p.protection.starts_with(&[3, 2, 4, 210, 6, 40]),
        "protection: {:?}",
        p.protection
    );
    let w = p.weapons.first().expect("у пикинёра есть оружие");
    assert_eq!(w.args, vec![0, 8, 0, 35, 100, 0, 100000]);
    assert_eq!(w.kind, "gc_obj_weapon_kind_pike");
    assert!(w.flag);

    // usage резолвится через dmscript.global (gc_obj_usage_lightinfantry = 20)
    assert_eq!(p.extra.get("usage"), Some(&20));

    // round-trip: RON сохраняется и читается без потерь (это вход импортёра)
    let tmp = std::env::temp_dir().join("spec_extractor_roundtrip_units.ron");
    db.save(&tmp).expect("сохранение RON");
    let back = SpecDb::load(&tmp).expect("обратное чтение RON");
    let _ = std::fs::remove_file(&tmp);
    assert_eq!(back.units.len(), db.units.len());
    assert_eq!(back.units["pikeman"].maxhp, 90);
}

/// Ожидаемые числа одного sid; `None` — «поле не задано ни одной применённой
/// веткой» (пустой вектор / отсутствие ключа).
struct Row {
    sid: &'static str,
    /// откуда числа: `unit.script:строки`
    src: &'static str,
    maxhp: i64,
    price: [i64; 6],
    protection: Option<[i64; 6]>,
    buildtime: i64,
    vision: Option<i64>,
    mercenary: bool,
    cost_percent: Option<&'static str>,
}

fn check(u: &UnitSpec, r: &Row) {
    let at = |what: &str| format!("{} ({}) — {what}", r.sid, r.src);
    assert_eq!(u.maxhp, r.maxhp, "{}", at("maxhp"));
    assert_eq!(u.price, r.price.to_vec(), "{}", at("price"));
    match r.protection {
        Some(p) => assert_eq!(u.protection, p.to_vec(), "{}", at("protection")),
        None => assert!(u.protection.is_empty(), "{}", at("protection не задан")),
    }
    assert_eq!(
        u.extra.get("buildtime"),
        Some(&r.buildtime),
        "{}",
        at("buildtime")
    );
    assert_eq!(u.extra.get("vision"), r.vision.as_ref(), "{}", at("vision"));
    assert_eq!(
        u.extra.get("bmercenary").is_some_and(|v| *v != 0),
        r.mercenary,
        "{}",
        at("bmercenary")
    );
    assert_eq!(
        u.extra_named.get("costpercent").map(String::as_str),
        r.cost_percent,
        "{}",
        at("costpercent")
    );
    assert!(
        u.notes.is_empty(),
        "{}: остались пометки {:?}",
        at("notes"),
        u.notes
    );
}

/// Ветвления `case nation of`, `case objprop.sid of` и `if (bmercenary)`
/// развёрнуты, а не пропущены: числа обязаны совпадать со скриптом.
///
/// Первые пять строк — промахи прежнего экстрактора, найденные судьёй;
/// остальные добраны так, чтобы задеть каждый вид ветвления.
#[test]
fn nation_and_mercenary_branches_match_script() {
    let Some(game) = game() else { return };
    let db = spec_extractor::extract_game(game).expect("извлечение из реального unit.script");

    let rows = [
        // --- пять промахов, зафиксированных судьёй ---
        // `if (bmercenary)`: наёмничий лучник (список sid — :613-614)
        Row {
            sid: "archerdip",
            src: "unit.script:1041-1060",
            maxhp: 20,                  // :1043
            price: [0, 0, 0, 15, 0, 0], // :1048
            protection: None,           // ветка лучника Protection не задаёт
            buildtime: 40,              // :1050
            vision: Some(1),
            mercenary: true,             // :1055
            cost_percent: Some("100.5"), // :1051
        },
        // вложенный `case objprop.sid of` внутри ветки мушкетёров
        Row {
            sid: "jannisary",
            src: "unit.script:843-851",
            maxhp: 65,                   // :844
            price: [55, 0, 0, 13, 5, 0], // :848
            protection: None,
            buildtime: 256, // :849
            vision: Some(1),
            mercenary: false,
            cost_percent: None,
        },
        // `case nation of 'ukr'` внутри ветки крестьян
        Row {
            sid: "peaukr",
            src: "unit.script:1211-1215",
            maxhp: 75,                   // :1212
            price: [100, 0, 0, 0, 0, 0], // база :1194
            protection: None,
            buildtime: 360, // :1213
            vision: Some(4),
            mercenary: false,
            cost_percent: None,
        },
        // `case nation of 'pol'` внутри ветки пикинёров
        Row {
            sid: "pikemanpol",
            src: "unit.script:642-648",
            maxhp: 90,                            // :643
            price: [25, 0, 0, 1, 0, 0],           // :645
            protection: Some([0, 0, 0, 0, 0, 0]), // :646
            buildtime: 96,                        // :647
            vision: Some(1),
            mercenary: false,
            cost_percent: None,
        },
        // `case nation of 'pru'` внутри ветки мушкетёров XVIII в.
        Row {
            sid: "musketeer18pru",
            src: "unit.script:960-967",
            maxhp: 100,                   // база :942 (ветка нации hp не трогает)
            price: [70, 0, 0, 80, 40, 0], // :966
            protection: None,
            buildtime: 192, // :967
            vision: Some(2),
            mercenary: false,
            cost_percent: None,
        },
        // --- свои строки: по одной на каждый вид ветвления ---
        // `if (objprop.sid='bagpiper')` — первая ветка цепочки :1124-1149
        Row {
            sid: "bagpiper",
            src: "unit.script:1124-1129",
            maxhp: 150,                   // :1126
            price: [120, 0, 0, 20, 0, 0], // :1127
            protection: None,
            buildtime: 224, // :1128
            vision: Some(5),
            mercenary: false,
            cost_percent: None,
        },
        // вторая ветка той же цепочки: `else if (objprop.sid='drummer18')`
        Row {
            sid: "drummer18",
            src: "unit.script:1131-1136",
            maxhp: 100,                  // :1133
            price: [50, 0, 0, 30, 0, 0], // :1134
            protection: None,
            buildtime: 192, // :1135
            vision: Some(8),
            mercenary: false,
            cost_percent: None,
        },
        // третья: `else case nation of 'rus'` — вложение case в else
        Row {
            sid: "drummerrus",
            src: "unit.script:1137-1143",
            maxhp: 100,                  // :1140
            price: [90, 0, 0, 15, 0, 0], // :1141
            protection: None,
            buildtime: 192, // :1142
            vision: Some(5),
            mercenary: false,
            cost_percent: None,
        },
        // ни одна ветка цепочки не сработала (nation 'mer'): чистая база
        Row {
            sid: "drummer",
            src: "unit.script:1114-1123",
            maxhp: 75,                   // :1115
            price: [60, 0, 0, 20, 0, 0], // :1116
            protection: None,
            buildtime: 160, // :1118
            vision: Some(6),
            mercenary: false,
            cost_percent: None,
        },
        // метка из двух наций: `case nation of 'tur', 'alg'`
        Row {
            sid: "pikemantur",
            src: "unit.script:649-655",
            maxhp: 95,                            // :650
            price: [55, 0, 0, 5, 0, 0],           // :652
            protection: Some([0, 0, 0, 0, 0, 0]), // :653
            buildtime: 176,                       // :654
            vision: Some(1),
            mercenary: false,
            cost_percent: None,
        },
        // вложенный `case objprop.sid of 'cuirassier'` — тяжёлая кавалерия
        Row {
            sid: "cuirassier",
            src: "unit.script:1439-1445",
            maxhp: 300,                               // база :1419
            price: [120, 0, 0, 35, 25, 0],            // :1441
            protection: Some([2, 4, 10, 160, 5, 80]), // :1442
            buildtime: 720,                           // 22.5*32, :1443
            vision: Some(3),
            mercenary: false,
            cost_percent: None,
        },
        // Ловушка оригинала: у 'archerturdip' nation = 'dip', а не 'tur',
        // поэтому турецкая ветка (:1021-1027) НЕ применяется — работает только
        // наёмничья. Повторяем движок буквально (:621-623).
        Row {
            sid: "archerturdip",
            src: "unit.script:621-623,1041-1060",
            maxhp: 20,
            price: [0, 0, 0, 15, 0, 0],
            protection: None,
            buildtime: 40,
            vision: Some(1),
            mercenary: true,
            cost_percent: Some("100.5"),
        },
        // Обратная сторона той же ловушки: у 'archerscodip' нация тоже 'dip',
        // а в список наёмников (:613-614) он НЕ входит — остаётся чистой
        // базовой веткой лучника, вопреки имени.
        Row {
            sid: "archerscodip",
            src: "unit.script:998-1017",
            maxhp: 40,                  // :998
            price: [20, 2, 0, 1, 0, 0], // :1013
            protection: None,
            buildtime: 48, // 1.5*32, :1015
            vision: Some(2),
            mercenary: false,
            cost_percent: None,
        },
    ];

    for r in &rows {
        let u = db
            .units
            .get(r.sid)
            .unwrap_or_else(|| panic!("нет sid {}", r.sid));
        check(u, r);
    }

    // Ни одной пометки «пропущен» на весь корпус: все три вида ветвления
    // мастер-case разрешимы по sid.
    let skipped: Vec<&str> = db
        .units
        .values()
        .filter(|u| u.notes.iter().any(|n| n.contains("пропущен")))
        .map(|u| u.sid.as_str())
        .collect();
    assert!(skipped.is_empty(), "остались пропуски: {skipped:?}");
}

/// `nation` — три последних символа sid (unit.script:621-623), а не поле
/// таблицы наций: именно поэтому 'archerturdip' турецким не считается.
#[test]
fn nation_is_sid_suffix() {
    assert_eq!(spec_extractor::nation_of("pikemanpol"), "pol");
    assert_eq!(spec_extractor::nation_of("archerturdip"), "dip");
    assert_eq!(spec_extractor::nation_of("pikeman"), "man");
    // sid короче четырёх символов нации не получает (`if StrLength(sid)>3`)
    assert_eq!(spec_extractor::nation_of("pea"), "");
    assert_eq!(spec_extractor::nation_of("peaa"), "eaa");
}

/// Короб коллизии из `.prop` здания (кирпич N-K142): плоские ключи
/// `collisionmeshproperty`, а у стен ВТОРАЯ секция того же файла
/// перекрывает высоту первой.
#[test]
fn collision_aabb_from_prop() {
    let Some(game) = game() else { return };
    let db = spec_extractor::extract_buildings(game).expect("извлечение зданий");

    // turbar.prop:62-67 — казарма турок: X −1.65…1.50, Y 0…1.80, Z −2.20…2.10.
    let bar = db.variants("turbar").next().expect("нет turbar").aabb;
    assert_eq!(bar, Some([-165, 150, 0, 180, -220, 210]));

    // eurswa.prop:38-43 — секция европейской стены (та, что строят скрипты;
    // `eurswa_01..08` — это её визуальные варианты, в ростере их нет):
    // X ±0.50, Y −0.50…1.05, Z 0.30…0.95.
    let wall = db.variants("eurswa").next().expect("нет eurswa").aabb;
    assert_eq!(wall, Some([-50, 50, -50, 105, 30, 95]));

    // Короб есть у большинства записей: своей секции нет у 17 `.prop` из
    // 369, плюс часть записей ростера вообще без файла объекта.
    let with_box = db.buildings.values().filter(|b| b.aabb.is_some()).count();
    assert!(
        with_box * 4 > db.buildings.len() * 3,
        "короб есть у трёх четвертей записей: {with_box} из {}",
        db.buildings.len()
    );
    // Высота положительная у каждой записи с коробом: `maxy > miny`.
    for b in db.buildings.values() {
        if let Some(a) = b.aabb {
            assert!(a[3] > a[2], "{}: пустой короб по высоте {a:?}", b.sid);
        }
    }
}

/// Точки выхода из `data/game/var/objcustom.cfg`: движок берёт ПОСЛЕДНЮЮ
/// запись секции (`exitPoints[exitCount-1]`, doprogressorders.inc:256-258).
#[test]
fn exit_points_from_objcustom() {
    let Some(game) = game() else { return };
    let db = spec_extractor::extract_buildings(game).expect("извлечение зданий");

    // objcustom.cfg: ausbar — :3-15 (вторая, последняя точка 1.98/2.26),
    // aussta — :14424, auscen — :15033 (там точек три, берётся третья).
    for (sid, expect) in [
        ("ausbar", [198, 226]),
        ("auscen", [195, 231]),
        ("aussta", [285, 177]),
    ] {
        // cid = 0 (`aus`): национальных зданий Австрии у других наций нет,
        // а маска и точки выхода вообще не зависят от нации (файл один на sid).
        let b = db.get(0, sid).unwrap_or_else(|| panic!("нет {sid}"));
        assert_eq!(b.exit_point, Some(expect), "{sid}: точка выхода");
    }

    // N-K13: ПРЕДПОСЛЕДНЯЯ точка — от неё к последней считается угол выхода
    // «из двери наружу» (`unit.script:4450-4451`). ausbar — objcustom.cfg:5-9
    // (-0.04/0.24), aussta — :14426-14430 (0.44/-0.62), auscen — :15040-15044
    // (0.65/0.98: у него ТРИ точки, значит предпоследняя это вторая, а не
    // первая).
    for (sid, expect) in [
        ("ausbar", [-4, 24]),
        ("auscen", [65, 98]),
        ("aussta", [44, -62]),
    ] {
        let b = db.get(0, sid).unwrap_or_else(|| panic!("нет {sid}"));
        assert_eq!(
            b.exit_point_prev,
            Some(expect),
            "{sid}: предпоследняя точка выхода"
        );
    }
    // Секции нет — нет и предпоследней.
    assert_eq!(db.get(0, "eurmil").unwrap().exit_point_prev, None);

    // Здание без секции ExitPoints — честно None плюс пометка.
    let mill = db.get(0, "eurmil").expect("нет eurmil");
    assert_eq!(mill.exit_point, None);
    assert!(mill.notes.iter().any(|n| n.contains("ExitPoints")));

    // Точки есть у большинства зданий, но не у всех (стены, шахты, mis*).
    // Считаем по РАЗНЫМ sid: одна и та же запись есть у каждой нации-владельца.
    let with: std::collections::BTreeSet<&str> = db
        .buildings
        .values()
        .filter(|b| b.exit_point.is_some())
        .map(|b| b.sid.as_str())
        .collect();
    assert!(
        with.len() > 150,
        "точек выхода нашлось всего {}",
        with.len()
    );
}

/// Шахты и ворота — вложенные ветви с прямыми присваиваниями
/// (запись реестра `tools.spec-extractor-mines`).
///
/// Шахта: `commonsid+'gol'/'iro'/'coa'` (unit.script:2311-2323) — числа из
/// `SetObjBuildingBaseSettings(.., True, 500, gc_obj_usage_mine)` (:2312),
/// `SetObjBuildingProperties(.., 2500, 300, 0)` (:2313),
/// `SetObjBasePrice(.., 0,100,100,0,0,0)` (:2314), `peasantabsorber := 5`
/// (:2315) и вложенного `case objprop.sid of … produce := 13` (:2318-2322).
///
/// Ворота: `if (objprop.sid=commonsid+'sga')` (unit.script:2279-2283) —
/// `bgate := True` и `maxhp := 32000` поверх 50000 стены (:2260).
#[test]
fn mines_and_gates_keep_nested_branch_values() {
    let Some(game) = game() else { return };
    let db = spec_extractor::extract_buildings(game).expect("извлечение зданий");

    // gc_resource_type_gold/iron/coal = 4/5/6 (dmscript.global:794-796).
    // Шахта у всех наций ОДНА — `eurgol`/`euriro`/`eurcoa` вписаны в ростер
    // литералом, без национального префикса (country.script:2864-2866),
    // поэтому `rusgol`, `spairo` и прочие — призраки меток, а не объекты.
    for (suffix, res) in [("gol", 4), ("iro", 5), ("coa", 6)] {
        let sid = format!("eur{suffix}");
        for cid in [0u8, 4, 5, 10, 21] {
            let b = db.get(cid, &sid).unwrap_or_else(|| panic!("нет {sid}"));
            assert_eq!(b.maxhp, 2500, "{sid}: maxhp (unit.script:2313)");
            assert_eq!(b.buildtime, 300, "{sid}: buildtime (unit.script:2313)");
            assert_eq!(b.costpercent, 100, "{sid}: costpercent 0 → 100");
            assert_eq!(b.score, 500, "{sid}: score (unit.script:2312)");
            assert_eq!(b.usage, 7, "{sid}: gc_obj_usage_mine (dmscript.global:314)");
            assert!(b.capture, "{sid}: bCapture (unit.script:2312)");
            assert_eq!(
                b.price,
                vec![0, 100, 100, 0, 0, 0],
                "{sid}: цена (unit.script:2314)"
            );
            assert_eq!(
                b.extra.get("peasantabsorber"),
                Some(&5),
                "{sid}: вместимость (unit.script:2315)"
            );
            assert_eq!(
                b.extra.get(&format!("produce[{res}]")),
                Some(&13),
                "{sid}: доход (unit.script:2319-2321)"
            );
            // соседние ресурсы вложенный case проставлять не должен
            for other in [4, 5, 6].into_iter().filter(|r| *r != res) {
                assert_eq!(
                    b.extra.get(&format!("produce[{other}]")),
                    None,
                    "{sid}: produce[{other}] не из этой ветки"
                );
            }
        }
    }

    // Ворота в каменной стене: bgate и maxhp 32000; сама стена — 50000.
    // Каменных стен в игре три набора, и каждый принадлежит своим нациям
    // (country.script:2872-2886): `eur` — всем, кроме ukr/tur/alg/rus,
    // `tur` — Турции и Алжиру, `rus` — России. У Украины каменной стены нет.
    for (common, cid) in [("eur", 0u8), ("tur", 10), ("rus", 4)] {
        let gate = db
            .get(cid, &format!("{common}sga"))
            .unwrap_or_else(|| panic!("нет {common}sga"));
        assert_eq!(gate.maxhp, 32000, "{common}sga: maxhp (unit.script:2282)");
        assert_eq!(gate.extra.get("bgate"), Some(&1), "{common}sga: bgate");
        let wall = db
            .get(cid, &format!("{common}swa"))
            .unwrap_or_else(|| panic!("нет {common}swa"));
        assert_eq!(wall.maxhp, 50000, "{common}swa: maxhp (unit.script:2260)");
        assert_eq!(wall.extra.get("bgate"), None, "{common}swa: не ворота");
    }
    assert!(
        db.get(5, "eurswa").is_none() && db.get(5, "russwa").is_none(),
        "у Украины каменной стены нет (country.script:2872-2886)"
    );

    // Частокол `ukrwwa`/`ukrwga` стоит в ростере ВСЕХ наций без условия
    // (country.script:2870-2871), а числа у него ДВА набора: ветка `if (ukr)`
    // (unit.script:2288-2308) читает флаг нации-владельца прототипа. Это и
    // есть случай, ради которого ключ справочника стал парой (нация, sid).
    let wga_ukr = db.get(5, "ukrwga").expect("нет ukrwga у Украины");
    assert_eq!(wga_ukr.extra.get("bgate"), Some(&1), "ukrwga: bgate");
    assert_eq!(wga_ukr.maxhp, 1500, "ukrwga у Украины (unit.script:2306)");
    let wga_aus = db.get(0, "ukrwga").expect("нет ukrwga у Австрии");
    assert_eq!(wga_aus.maxhp, 1000, "ukrwga у прочих (unit.script:2308)");

    let wwa_ukr = db.get(5, "ukrwwa").expect("нет ukrwwa у Украины");
    assert_eq!(
        (wwa_ukr.maxhp, wwa_ukr.buildtime),
        (2500, 26),
        "ukrwwa у Украины (unit.script:2289)"
    );
    assert_eq!(
        wwa_ukr.price,
        vec![0, 12, 0, 0, 0, 0],
        "ukrwwa у Украины (unit.script:2292)"
    );
    assert_eq!(
        wwa_ukr.extra.get("consume[2]"),
        Some(&40),
        "ukrwwa у Украины (unit.script:2296)"
    );
    let wwa_aus = db.get(0, "ukrwwa").expect("нет ukrwwa у Австрии");
    assert_eq!(
        (wwa_aus.maxhp, wwa_aus.buildtime),
        (1500, 18),
        "ukrwwa у прочих (unit.script:2287)"
    );
    assert_eq!(wwa_aus.price, vec![0, 10, 0, 0, 0, 0], "unit.script:2290");
    assert_eq!(
        wwa_aus.extra.get("consume[2]"),
        Some(&32),
        "unit.script:2294"
    );

    // Порт Украины — тот же механизм: `if (ukr)` поверх ветки `commonrus`
    // (unit.script:2173-2187). До ключа (нация, sid) сюда попадали русские
    // числа: 45000 hp при цене 1200 дерева / 800 камня / 400 железа.
    let por = db.get(5, "ukrpor").expect("нет ukrpor");
    assert_eq!(por.maxhp, 45000, "ukrpor: maxhp (unit.script:2185)");
    assert_eq!(
        por.price,
        vec![0, 2000, 0, 0, 0, 0],
        "ukrpor: цена (unit.script:2186)"
    );
}

/// Ключ справочника — пара (нация, sid): sid, которого нет ни в одном ростере,
/// в справочник не попадает (`gCountry[cid].members`, country.script:2610-2909).
///
/// Проверяется тремя семействами призраков, которые давал прежний
/// «label-driven» разбор:
/// * `misdip` и прочие `mis<суффикс>` — блок национальных зданий при
///   `incid = mis` не исполняется вовсе (`if (not mis)`, unit.script:2103);
/// * `ukrmil`, `spatow`, `porsto` — у этих наций общее здание носит другой
///   префикс (`commonName`, country.script:2845-2863);
/// * `rusgol`, `spairo` — шахта в ростере одна на всех, `eurgol`
///   (country.script:2864-2866).
#[test]
fn roster_filter_drops_phantom_sids() {
    let Some(game) = game() else { return };
    let db = spec_extractor::extract_buildings(game).expect("извлечение зданий");
    let sids: std::collections::BTreeSet<&str> =
        db.buildings.keys().map(|(_, s)| s.as_str()).collect();
    for phantom in [
        "misdip", "miscen", "misbar", "misaca", "missta", "misart", "mistem", "mishou", "misbla",
        "misba2", "ukrmil", "ukrsto", "ukrtow", "ukrmar", "spamil", "spatow", "spapor", "pormil",
        "porsto", "rusgol", "spairo", "turcoa", "ukrba2", "turba2", "algba2",
    ] {
        assert!(!sids.contains(phantom), "призрак {phantom} в справочнике");
    }
    // А настоящие объекты — на месте, у своих наций.
    for (cid, sid) in [
        (12u8, "misblg"),
        (12, "misyurt"),
        (12, "miscommandcenter"),
        (5, "rusmil"),
        (3, "spamar"),
        (15, "porpor"),
        (21, "scoba2"),
    ] {
        assert!(db.get(cid, sid).is_some(), "нет {sid} у нации {cid}");
    }
}

/// Наборы стартовой расстановки из живого `startingsettings.cfg`
/// (`docs/spec/start-layout.md` §3.6-3.9). Планка data: числа — из файла,
/// ссылки в комментариях.
#[test]
fn extracts_real_starting_settings() {
    let Some(game) = game() else { return };
    let db = spec_extractor::starting::read(game);

    // 14 наборов (0..13) + вторые версии наборов 1..4 + шаблон -1 = 19.
    assert_eq!(db.settings.len(), 19, "записей в startingsettings.cfg");
    assert!(
        db.settings.iter().any(|s| s.startid == -1),
        "шаблон на месте"
    );
    for startid in 0..=13 {
        assert_eq!(
            db.matching(startid, data::starting::DATA_VERSION).count(),
            1,
            "набор {startid} при gDataVersion = 92"
        );
    }

    // Набор 4 «Множество крестьян» (cfg:720-730, 773-779): прибавка и маска.
    let s = db.select(4, data::starting::DATA_VERSION).expect("набор 4");
    assert_eq!(s.add_resources, [20000, 0, 0, 0, 6000, 9000]);
    let g = s.group_for("aus").expect("Австрия в первой группе");
    assert_eq!(g.mask.len(), 6, "шесть строк маски");
    assert_eq!(g.mask[0].chars().count(), 41, "41 символ в строке");
    assert_eq!(
        g.mask[0].chars().filter(|c| *c == 'X').count(),
        22,
        "22 крестьянина в строке (8+6+8)"
    );
    // Блокгаузы нации mis по краям третьей строки (cfg:776).
    assert!(g.mask[2].contains('Q') && g.mask[2].contains('W'));
    let q = g.legends.iter().find(|l| l.key == "Q").expect("легенда Q");
    assert_eq!(
        (q.role, q.countrysid.as_str(), q.basename.as_str()),
        (0, "mis", "misblg")
    );

    // Набор 11 «Деревня» (cfg:2527-2534): единственный с ратушей (role 3).
    let v = db
        .select(11, data::starting::DATA_VERSION)
        .expect("набор 11");
    assert_eq!(v.add_resources, [1000, 1000, 1000, 1000, 2500, 2500]);
    let g = v.group_for("aus").expect("Австрия");
    let roles: Vec<i64> = g.legends.iter().map(|l| l.role).collect();
    assert!(roles.contains(&3), "ратуша (gc_ai_unit_center = 3)");
    assert!(roles.contains(&9), "конюшня (gc_ai_unit_stable = 9)");
    assert!(roles.contains(&17), "дом (gc_ai_unit_house = 17)");

    // По-национальный блок addresources, мёртвый в оригинале (cfg:1802).
    let towers = db.select(6, data::starting::DATA_VERSION).expect("набор 6");
    let ukr = towers.group_for("ukr").expect("группа Украины");
    assert_eq!(ukr.add_resources, [0, 10000, 0, 0, 0, 0]);
}

/// Строи из живого `formations.cfg` (`docs/spec/formations.md` §3-§4).
/// Планка data: 149 записей, вместимости-пороги, побитовые дубликаты.
#[test]
fn extracts_real_formations() {
    let Some(game) = game() else { return };
    let db = spec_extractor::formations::read(game);
    assert_eq!(db.formations.len(), 149, "записей в formations.cfg");

    let by_sid = |sid: &str| {
        db.formations
            .iter()
            .find(|f| f.sid == sid)
            .unwrap_or_else(|| panic!("нет строя {sid}"))
    };

    // Пехота: LINE36 — два ряда по 18 и пара офицерских клеток сзади
    // (formations.cfg:837-849).
    let line36 = by_sid("LINE36");
    assert_eq!((line36.width(), line36.height()), (18, 4));
    assert_eq!(line36.count_units(), 36);
    assert_eq!(line36.count_officers(), 2);
    assert_eq!(line36.bonus, [2, 2, 7, 7]);
    assert_eq!(line36.symmetry, 1);
    assert_eq!(
        line36.mask[0],
        "*".repeat(18),
        "строка 0 — передняя шеренга"
    );
    assert_eq!(line36.mask[3], "....O........O....");

    // Каре — полый прямоугольник, офицеры ВНУТРИ (formations.cfg:984-1002).
    let kare36 = by_sid("KARE36");
    assert_eq!((kare36.width(), kare36.height()), (10, 10));
    assert_eq!(kare36.count_units(), 36);
    assert_eq!(kare36.mask[6], "*..O..O..*");

    // Пехотные пороги 15/36/72/120/196/400 и бонус 3/3 у четырёхсот.
    for (sid, units) in [
        ("LINE15", 15),
        ("LINE36", 36),
        ("LINE72", 72),
        ("LINE120", 120),
        ("LINE196", 196),
        ("LINE400", 400),
    ] {
        assert_eq!(by_sid(sid).count_units(), units, "{sid}");
    }
    assert_eq!(by_sid("LINE400").bonus, [3, 3, 7, 7]);
    assert_eq!(by_sid("LINE36NB").bonus, [0; 4], "дипломатическая копия");
    assert_eq!(
        by_sid("LINE36NB").mask,
        by_sid("LINE36").mask,
        "маски NB те же"
    );

    // Кавалерия: три размера 40/90/160, бонусы 1/1/1/1, клеток офицера нет.
    for stype in ["TRI", "PRUS", "SHER"] {
        for (suffix, units) in [("3", 40), ("2", 90), ("", 160)] {
            let f = by_sid(&format!("{stype}{suffix}"));
            assert_eq!(f.count_units(), units, "{stype}{suffix}");
            assert_eq!(f.count_officers(), 0, "{stype}{suffix}");
            assert_eq!(f.bonus, [1, 1, 1, 1], "{stype}{suffix}");
        }
        // Дубликаты `*0` (country.script:2503-2505) побитово равны основным.
        for (a, b) in [
            (format!("{stype}3"), format!("{stype}03")),
            (format!("{stype}2"), format!("{stype}02")),
            (stype.to_string(), format!("{stype}0")),
        ] {
            let (x, y) = (by_sid(&a), by_sid(&b));
            assert_eq!(x.mask, y.mask, "{a} и {b}: маски");
            assert_eq!(x.bonus, y.bonus, "{a} и {b}: бонусы");
            assert_eq!(x.symmetry, y.symmetry, "{a} и {b}: symmetry");
        }
    }
    // Клин: TRI3 — 4/8/12/16 по шеренгам сверху вниз (formations.cfg:1573-1578).
    let tri3 = by_sid("TRI3");
    let per_row: Vec<usize> = tri3
        .mask
        .iter()
        .map(|r| r.chars().filter(|c| *c == '*').count())
        .collect();
    assert_eq!(per_row, vec![4, 8, 12, 16]);

    // «Семи мортир» не бывает: LINEMORB7 вмещает шесть (спека §4.5).
    assert_eq!(by_sid("LINEMORB6").count_units(), 6);
    assert_eq!(by_sid("LINEMORB7").count_units(), 6);
    assert_eq!(by_sid("LINEMORB8").count_units(), 8);

    // Каждая маска, на которую ссылается country.script, существует.
    for e in data::formation::OFFICERS {
        for list in e.masks {
            for sid in list {
                assert!(
                    db.formations.iter().any(|f| f.sid == *sid),
                    "{}: маски {sid} нет в файле",
                    e.officer
                );
            }
        }
    }
}

#[test]
fn algerian_props_inherit_seven_masks() {
    let Some(game) = game() else { return };
    let db = spec_extractor::extract_buildings(game).unwrap();
    for suffix in ["aca", "art", "bar", "bla", "dip", "sta", "tem"] {
        let alg = format!("alg{suffix}");
        let tur = format!("tur{suffix}");
        let alg = db.variants(&alg).next().unwrap();
        let tur = db.variants(&tur).next().unwrap();
        assert!(!alg.mask.is_empty());
        assert_eq!(alg.mask, tur.mask);
    }
    let stable = db.variants("algsta").next().unwrap();
    assert_eq!(stable.mask.len(), 13);
    assert!(stable.mask.iter().all(|row| row.len() == 14));
    assert_eq!(
        stable
            .mask
            .iter()
            .map(|row| row.bytes().filter(|&b| b == b'1').count())
            .sum::<usize>(),
        99
    );
}

#[test]
fn all_building_masks_from_fresh_and_legacy_databases_agree() {
    let Some(game) = game() else { return };
    let fresh = spec_extractor::extract_buildings(game).unwrap();
    assert_eq!(fresh.buildings.len(), 504);
    assert_eq!(
        fresh
            .buildings
            .values()
            .filter(|b| !b.mask.is_empty())
            .count(),
        458
    );
    let mut legacy = fresh.clone();
    let mut repaired = 0;
    for ((cid, sid), building) in &mut legacy.buildings {
        if *cid == 11
            && [
                "algaca", "algart", "algbar", "algbla", "algdip", "algsta", "algtem",
            ]
            .contains(&sid.as_str())
        {
            building.mask.clear();
            repaired += 1;
        }
    }
    assert_eq!(repaired, 7);
    let path = std::env::temp_dir().join(format!(
        "cossacks_building_masks_legacy_{}.ron",
        std::process::id()
    ));
    legacy.save(&path).unwrap();
    let loaded = data::BuildingDb::load(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(loaded.buildings, fresh.buildings);
    // Остальные пустые маски — три класса вариативных ворот (country.script:
    // 2871,2880,2885) и неиграбельные tat/lit (country.script:4230-4274).
    for ((cid, sid), b) in &loaded.buildings {
        if b.mask.is_empty() {
            assert!(
                matches!(sid.as_str(), "ukrwga" | "russga" | "tursga") || matches!(cid, 22 | 23),
                "{cid}:{sid}"
            );
        } else {
            assert!(
                b.mask
                    .iter()
                    .map(|r| r.bytes().filter(|&c| c == b'1').count())
                    .sum::<usize>()
                    > 1,
                "{cid}:{sid}"
            );
        }
    }
}

/// Числа и порядок всех записей wallcustom.cfg:1-511.
#[test]
fn all_wall_builder_points_survive_extraction_and_cache_refresh() {
    let Some(game) = game() else { return };
    let fresh = spec_extractor::extract_buildings(game).unwrap();
    let table = &fresh.wall_builder_points;
    let counts = [4, 4, 4, 4, 12, 4, 4, 4, 4, 4, 4, 4, 4, 12, 12, 11, 10];
    assert_eq!(table.len(), counts.len());
    assert!(!table.contains_key(&0));
    let mut digest = 0xcbf29ce484222325_u64;
    let mut hash_int = |n: i64| {
        for byte in n.to_le_bytes() {
            digest = (digest ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
    };
    for (v, count) in (1..=17).zip(counts) {
        let points = &table[&v];
        assert_eq!(points.len(), count, "variation {v}");
        hash_int(i64::from(v));
        hash_int(count as i64);
        for [x, z] in points {
            hash_int(*x);
            hash_int(*z);
        }
    }
    // FNV-1a по little-endian i64: номер, число точек, пары в порядке файла.
    // Эталон посчитан отдельно по десятичным координатам wallcustom.cfg:1-511.
    assert_eq!(digest, 0x2c1a40aa1420ab73);
    assert_eq!(table[&1][0], [-250, 900]); // wallcustom.cfg:5-8
    assert_eq!(table[&17][9], [1900, 100]); // wallcustom.cfg:505-508
    let masks = &fresh.gate_masks["eursga"];
    for (v, width, height) in [(14, 6, 2), (15, 2, 6), (16, 8, 8), (17, 8, 10)] {
        // eursga_14.prop:31-34, eursga_15.prop:31-38,
        // eursga_16.prop:31-40, eursga_17.prop:31-42.
        assert_eq!(masks[&v].len(), height);
        assert!(masks[&v].iter().all(|row| row.len() == width));
    }

    let mut legacy = fresh.clone();
    legacy.wall_builder_points.clear();
    legacy.gate_masks.clear();
    let path = std::env::temp_dir().join(format!(
        "cossacks_wall_builder_legacy_{}.ron",
        std::process::id()
    ));
    legacy.save(&path).unwrap();
    spec_extractor::wallcustom::refresh_cache(game, &path).unwrap();
    let loaded = data::BuildingDb::load(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(loaded.buildings, fresh.buildings);
    assert_eq!(loaded.wall_builder_points, fresh.wall_builder_points);
    assert_eq!(loaded.gate_masks, fresh.gate_masks);
}
